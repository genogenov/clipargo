//! `Subscribe` and its events through the real `clipleafd` binary, together with `List`'s page
//! cursor (PROTOCOL.md §6, §7): pages by `before_seq` with changes between them, the events of
//! an evicting insert, the baseline of a `Subscribe` with no gap after it, a subscriber that
//! stops reading (its queued changes, then `Cleared`, then the later ones), and the
//! `SelectionChanged` paths of the Wayland thread (a new copy, a duplicate, an unrecorded copy, a
//! clear, a restore while a fetch still runs).
//!
//! The history's limit is 100 entries. A test waits for a change through a subscriber that
//! reads: every copy ends with the `SelectionChanged` that names it (or `nil` when it is not
//! recorded), so `copy_seen` returns once the copy is visible to every client. That also paces
//! the copies of the overflow test, where the WAL helpers can't (evictions write Delete records
//! first).

mod common;

use std::collections::{HashMap, HashSet};

use clipleaf_ipc::{
    client::{Client, error::ClientError},
    protocol::{
        handshake::ErrorCode,
        v1::models::{
            EntrySummary, Event, EventSelection, Formats, List, ListReply, Restore, Selection, SelectionChanged, Subscribe, SubscribeReply,
            ThumbState,
        },
    },
};
use common::{ipc::*, *};

const LIMIT: usize = 100;
const PASSWORD_HINT: &str = "x-kde-passwordManagerHint";

fn client(daemon: &mut Daemon) -> Client {
    drop(connect(daemon)); // waits until the daemon listens
    Client::connect_handshake(daemon.socket(), 4096, 64 * 1024, Some(GUARD)).expect("handshake")
}

fn subscribe(client: &mut Client, thumbs: bool) -> SubscribeReply {
    client.call(&Subscribe { thumbs }).expect("Subscribe")
}

fn list(client: &mut Client, before_seq: Option<u64>, limit: Option<u32>) -> ListReply {
    client
        .call(&List {
            query: None,
            before_seq,
            limit,
            thumbs: false,
        })
        .expect("List")
}

/// The next event, read from the socket if none is queued; fails after `GUARD` of silence.
fn next(client: &mut Client) -> Event {
    client.next_event(Some(GUARD)).expect("an event").expect("no event within GUARD")
}

/// Every event already read with a reply, in order.
fn queued(client: &mut Client) -> Vec<Event> {
    let mut events = Vec::new();
    while let Some(event) = client.next_queued_event().expect("a queued event") {
        events.push(event);
    }
    events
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

fn selection_of(event: &Event) -> Option<Option<u64>> {
    match event {
        Event::SelectionChanged(SelectionChanged {
            selection: EventSelection::Clipboard,
            id,
        }) => Some(*id),
        _ => None,
    }
}

fn sel(id: Option<u64>) -> Event {
    Event::SelectionChanged(SelectionChanged {
        selection: EventSelection::Clipboard,
        id,
    })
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

fn text(i: usize) -> Vec<u8> {
    format!("entry {i}").into_bytes()
}

/// Fills the history to the limit with `text(0..LIMIT)`; returns their ids, oldest first.
fn fill(daemon: &mut Daemon, reader: &mut Client) -> Vec<u64> {
    (0..LIMIT).map(|i| added_id(&copy_seen(daemon, reader, &text(i)))).collect()
}

fn ids(entries: &[EntrySummary]) -> Vec<u64> {
    entries.iter().map(|e| e.id).collect()
}

/// A client's view of the history, built from pages and events as PROTOCOL §7 says.
#[derive(Default)]
struct View(HashMap<u64, EntrySummary>);

impl View {
    fn apply(&mut self, event: &Event) {
        match event {
            Event::Added(m) => {
                self.0.insert(m.entry.id, m.entry.clone());
            }
            Event::Updated(m) => {
                self.0.insert(m.entry.id, m.entry.clone());
            }
            Event::Removed(m) => {
                self.0.remove(&m.id);
            }
            Event::Cleared => panic!("unexpected Cleared"),
            Event::SelectionChanged(_) => {}
        }
    }

    fn apply_page(&mut self, page: &ListReply) {
        for entry in &page.entries {
            self.0.insert(entry.id, entry.clone());
        }
    }

    fn newest_first(&self) -> Vec<EntrySummary> {
        let mut entries: Vec<_> = self.0.values().cloned().collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.seq));
        entries
    }
}

#[test]
fn pages_by_cursor_stay_disjoint_while_entries_are_added_moved_and_evicted_and_with_the_events_add_up_to_the_history() {
    let mut daemon = Daemon::start();
    let mut pacer = client(&mut daemon);
    subscribe(&mut pacer, false);
    let e = fill(&mut daemon, &mut pacer);

    // The paging client: Subscribe first, then page, applying every frame in arrival order.
    let mut c = client(&mut daemon);
    assert_eq!(subscribe(&mut c, false).entries, LIMIT as u64);
    let mut view = View::default();

    // Changes between the pages: new copies (each evicts the oldest entry), and duplicates of an
    // entry not fetched yet (it moves above the cursor) and of one already fetched.
    let mut between: Vec<Vec<Vec<u8>>> = vec![
        vec![b"new 1".to_vec(), text(50)],
        vec![text(90), b"new 2".to_vec()],
        vec![b"new 3".to_vec()],
    ];
    between.reverse();
    let mut new_ids = Vec::new();
    let (mut cursor, mut seen_ids, mut pages) = (None, HashSet::new(), 0);
    loop {
        let page = list(&mut c, cursor, Some(30));
        // Events that came before the page's reply first, then the page.
        for event in queued(&mut c) {
            view.apply(&event);
        }
        view.apply_page(&page);
        pages += 1;

        // The page is exactly the entries below the cursor right now, and `remaining` the rest.
        let all = list(&mut pacer, None, None);
        assert_eq!(all.total as usize, LIMIT);
        let below: Vec<_> = all.entries.iter().filter(|x| cursor.is_none_or(|c| x.seq < c)).cloned().collect();
        assert_eq!(page.entries, below[..below.len().min(30)], "page {pages}");
        assert_eq!(page.remaining as usize, below.len() - page.entries.len(), "page {pages}");
        assert_eq!(page.total, all.total, "page {pages}");
        for entry in &page.entries {
            assert!(cursor.is_none_or(|c| entry.seq < c), "page {pages} reaches above the cursor");
            assert!(seen_ids.insert(entry.id), "entry {} on two pages", entry.id);
        }

        for copy in between.pop().unwrap_or_default() {
            let events = copy_seen(&mut daemon, &mut pacer, &copy);
            if copy.starts_with(b"new") {
                new_ids.push(added_id(&events));
            }
        }
        if page.remaining == 0 {
            break;
        }
        cursor = Some(page.entries.last().unwrap().seq);
    }
    assert_eq!(pages, 4);
    assert!(between.is_empty(), "the history ran out of pages before the changes did");
    // Moved to the top before its page came: no page listed it, its Updated brought it.
    assert!(!seen_ids.contains(&e[50]) && view.0.contains_key(&e[50]));

    // One more eviction, now of an entry that was fetched on the last page.
    let last = added_id(&copy_seen(&mut daemon, &mut pacer, b"new 4"));
    assert!(seen_ids.contains(&e[3]));
    let mut events = queued(&mut c);
    while !events.iter().any(|e| selection_of(e) == Some(Some(last))) {
        events.push(next(&mut c));
    }
    for event in &events {
        view.apply(event);
    }

    let fresh = list(&mut pacer, None, None);
    assert_eq!(fresh.total as usize, LIMIT);
    assert_eq!(view.newest_first(), fresh.entries);
    assert_eq!(ids(&fresh.entries[..6]), [last, new_ids[2], new_ids[1], e[90], e[50], new_ids[0]]);
    assert!((0..4).all(|i| !view.0.contains_key(&e[i])), "evicted entries are gone");
}

#[test]
fn an_insert_at_the_limit_sends_the_eviction_and_the_new_entry_then_the_selection() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c, false);
    let e = fill(&mut daemon, &mut c);

    let events = copy_seen(&mut daemon, &mut c, b"one too many");
    assert_eq!(events.len(), 3, "{events:?}");
    let new = added_id(&events);
    // One update: its events may come in any order, the selection after the entry it names.
    let removed: Vec<u64> = events
        .iter()
        .filter_map(|ev| match ev {
            Event::Removed(r) => Some(r.id),
            _ => None,
        })
        .collect();
    assert_eq!(removed, [e[0]], "{events:?}");
    assert_eq!(events[2], sel(Some(new)));

    let all = list(&mut c, None, None);
    assert_eq!((all.total, all.entries.len()), (LIMIT as u64, LIMIT));
    assert_eq!(all.entries[0].id, new);
    assert!(!ids(&all.entries).contains(&e[0]));
}

#[test]
fn copies_right_after_the_subscribe_reply_all_arrive_as_events_and_the_reply_is_the_history_before_them() {
    let mut daemon = Daemon::start();
    let mut pacer = client(&mut daemon);
    subscribe(&mut pacer, false);
    let before: Vec<u64> = (0..3).map(|i| added_id(&copy_seen(&mut daemon, &mut pacer, &text(i)))).collect();

    let mut c = client(&mut daemon);
    let baseline = subscribe(&mut c, false);
    assert_eq!(
        baseline,
        SubscribeReply {
            entries: 3,
            clipboard_id: Some(before[2]),
            primary_id: None,
        }
    );
    // No wait between the reply and the first copy. (Each copy is read before the next: a
    // copy that replaces one still being read takes the selection from it.)
    let mut events = Vec::new();
    for i in 3..6 {
        events.extend(copy_seen(&mut daemon, &mut c, &text(i)));
    }
    let all = list(&mut c, None, None);
    assert_eq!(all.total, 6);
    let after: Vec<u64> = ids(&all.entries)[..3].iter().rev().copied().collect();
    let mut expected = Vec::new();
    for (i, id) in after.iter().enumerate() {
        match &events[2 * i] {
            Event::Added(a) => assert_eq!((a.entry.id, &a.entry.types[0].preview), (*id, &text(3 + i))),
            other => panic!("expected Added({id}), got {other:?}"),
        }
        expected.push(sel(Some(*id)));
    }
    let selections: Vec<Event> = events.iter().filter(|e| selection_of(e).is_some()).cloned().collect();
    assert_eq!(selections, expected);
    assert_eq!(events.len(), 6, "{events:?}");
    assert_eq!(ids(&all.entries)[3..], [before[2], before[1], before[0]]);
}

#[test]
fn a_subscriber_that_stops_reading_gets_its_queued_changes_then_cleared_then_the_later_changes() {
    let mut daemon = Daemon::start();
    // Reads every change as it happens, and paces the copies.
    let mut reader = client(&mut daemon);
    subscribe(&mut reader, false);
    // Subscribes and then reads nothing while the copies run.
    let mut stalled = client(&mut daemon);
    subscribe(&mut stalled, false);

    // 5 KiB previews (payload files: the WAL stays small): about 4.5 MB of events, past the 1 MiB
    // the daemon encodes for a connection that doesn't read, plus 1024 queued changes.
    let mut all_events = Vec::new();
    for i in 0..900usize {
        let body: Vec<u8> = format!("{i:05} ").bytes().cycle().take(6 * 1024).collect();
        all_events.extend(copy_seen(&mut daemon, &mut reader, &body));
    }

    // The stalled one: a prefix of every change, in the same order, then one Cleared.
    let mut prefix = Vec::new();
    loop {
        match next(&mut stalled) {
            Event::Cleared => break,
            event => prefix.push(event),
        }
        assert!(prefix.len() < all_events.len(), "no Cleared after every change");
    }
    assert!(prefix.len() > 1024, "only {} changes before Cleared", prefix.len());
    assert!(
        prefix[..] == all_events[..prefix.len()],
        "the changes before Cleared are not the first ones"
    );

    // Cleared means: re-List. The new snapshot is the history.
    let relisted = list(&mut stalled, None, None);
    let mut view = View::default();
    for event in &all_events {
        view.apply(event);
    }
    assert_eq!(
        relisted.entries,
        view.newest_first(),
        "the reading subscriber's view or the re-List is off"
    );
    assert_eq!(relisted, list(&mut reader, None, None));

    // Changes after Cleared reach both again, identically.
    let mut later = Vec::new();
    for i in 0..3 {
        later.extend(copy_seen(&mut daemon, &mut reader, format!("later {i}").as_bytes()));
    }
    let mut stalled_later = queued(&mut stalled);
    while stalled_later.len() < later.len() {
        stalled_later.push(next(&mut stalled));
    }
    assert!(stalled_later == later, "{stalled_later:?}\n!=\n{later:?}");
}

#[test]
fn a_second_subscribe_drops_the_changes_still_queued_and_only_later_ones_follow_its_reply() {
    let mut daemon = Daemon::start();
    let mut reader = client(&mut daemon);
    subscribe(&mut reader, false);
    let mut stalled = client(&mut daemon);
    subscribe(&mut stalled, false);

    // About 2 MB of events: past the socket buffer and the 1 MiB the daemon encodes for a
    // connection that doesn't read, so the last copies' changes wait in its queue (well under
    // the 1024 that would drop it).
    for i in 0..400usize {
        let body: Vec<u8> = format!("{i:05} ").bytes().cycle().take(6 * 1024).collect();
        copy_seen(&mut daemon, &mut reader, &body);
    }

    let reply = subscribe(&mut stalled, false);
    assert_eq!(reply.entries, LIMIT as u64);
    // everything sent before the reply is in its state
    stalled.discard_queued_events();

    let later = copy_seen(&mut daemon, &mut reader, b"later");
    let mut stalled_later = Vec::new();
    while stalled_later.len() < later.len() {
        stalled_later.push(next(&mut stalled));
    }
    assert!(stalled_later == later, "{stalled_later:?}\n!=\n{later:?}");
}

#[test]
fn a_new_copy_is_added_before_the_selection_names_it() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    assert_eq!(subscribe(&mut c, false).clipboard_id, None);
    let events = copy_seen(&mut daemon, &mut c, b"new");
    assert_eq!(events.len(), 2, "{events:?}");
    let id = added_id(&events);
    assert!(matches!(&events[0], Event::Added(_)), "{events:?}");
    assert_eq!(events[1], sel(Some(id)));
}

#[test]
fn a_duplicate_copy_moves_the_entry_to_the_top_and_the_selection_names_the_existing_entry() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c, false);
    let old = added_id(&copy_seen(&mut daemon, &mut c, b"old"));
    let newer = added_id(&copy_seen(&mut daemon, &mut c, b"newer"));

    let events = copy_seen(&mut daemon, &mut c, b"old");
    assert_eq!(events.len(), 2, "{events:?}");
    let top = list(&mut c, None, None);
    match &events[0] {
        Event::Updated(u) => assert_eq!(u.entry, top.entries[0], "the Updated is the entry as listed"),
        other => panic!("expected Updated, got {other:?}"),
    }
    assert_eq!(ids(&top.entries), [old, newer]);
    assert!(top.entries[0].seq > top.entries[1].seq);
    assert_eq!(events[1], sel(Some(old)));
}

#[test]
fn a_copy_that_is_not_recorded_empties_the_selection_and_a_clear_then_restores_the_newest_entry() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c, false);
    let kept = added_id(&copy_seen(&mut daemon, &mut c, b"kept"));

    // A password manager's copy: never fetched, never recorded.
    let secret = daemon.new_offer();
    daemon.send(&[offer(secret, &[UTF8, PASSWORD_HINT]), selection(secret)]);
    assert_eq!(until_selection(&mut c), [sel(None)]);

    daemon.send(&[cleared()]);
    assert_eq!(until_selection(&mut c), [sel(Some(kept))]);
    let source = daemon.wait_restore();
    assert_eq!(daemon.paste(source.id, UTF8.as_bytes()), b"kept");
    assert_eq!(ids(&list(&mut c, None, None).entries), [kept]);
}

#[test]
fn a_clear_of_the_recorded_newest_entry_empties_the_selection_then_restores_it() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c, false);
    copy_seen(&mut daemon, &mut c, b"older");
    let newest = added_id(&copy_seen(&mut daemon, &mut c, b"newest"));

    daemon.send(&[cleared()]);
    assert_eq!(until_selection(&mut c), [sel(None)]);
    assert_eq!(until_selection(&mut c), [sel(Some(newest))]);
    let source = daemon.wait_restore();
    assert_eq!(daemon.paste(source.id, UTF8.as_bytes()), b"newest");
}

#[test]
fn a_clear_while_a_copy_is_still_being_read_restores_that_copy_once_it_is_recorded() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c, false);
    copy_seen(&mut daemon, &mut c, b"older");

    let slow = daemon.new_offer();
    daemon.send(&[offer(slow, &[UTF8]), selection(slow)]);
    let receive = daemon.receives_until(slow).pop().unwrap();
    daemon.send(&[cleared()]);
    assert_eq!(until_selection(&mut c), [sel(None)]);

    answer(receive, b"slow copy");
    let events = until_selection(&mut c);
    let id = added_id(&events);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[1], sel(Some(id)));
    let source = daemon.wait_restore();
    assert_eq!(daemon.paste(source.id, UTF8.as_bytes()), b"slow copy");
}

#[test]
fn a_restore_while_a_copy_is_still_being_read_keeps_the_restored_entry_as_the_selection() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c, false);
    let picked = added_id(&copy_seen(&mut daemon, &mut c, b"picked"));
    let other = added_id(&copy_seen(&mut daemon, &mut c, b"other"));

    // A source that is slow to answer: its fetch is still running during the restore.
    let slow = daemon.new_offer();
    daemon.send(&[offer(slow, &[UTF8]), selection(slow)]);
    let receive = daemon.receives_until(slow).pop().unwrap();
    c.call(&Restore {
        id: picked,
        selection: Selection::Clipboard,
        formats: Formats::All,
        mime: None,
    })
    .expect("Restore");
    daemon.wait_restore();

    answer(receive, b"late");
    let mut events = queued(&mut c);
    while !events.iter().any(|e| matches!(e, Event::Added(_))) {
        events.push(next(&mut c));
    }
    let late = added_id(&events);
    assert!(late != picked && late != other);
    // A request through the daemon's main loop after the fetch ended, then the selection state.
    match c.call(&Restore {
        id: 999_999,
        selection: Selection::Clipboard,
        formats: Formats::All,
        mime: None,
    }) {
        Err(ClientError::ResponseError(e)) => assert_eq!(e.code, ErrorCode::NotFound),
        other => panic!("expected not_found, got {other:?}"),
    }
    let state = subscribe(&mut c, false);
    events.extend(queued(&mut c));
    let selections: Vec<Option<u64>> = events.iter().filter_map(selection_of).collect();
    assert_eq!(selections, [Some(picked)], "{events:?}");
    assert_eq!(state.clipboard_id, Some(picked));
    // The late copy is recorded below the restored entry.
    assert_eq!(ids(&list(&mut c, None, None).entries), [picked, late, other]);
}

#[test]
fn a_second_subscribe_returns_the_current_state_and_takes_its_thumbs_choice() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    assert_eq!(
        subscribe(&mut c, false),
        SubscribeReply {
            entries: 0,
            clipboard_id: None,
            primary_id: None,
        }
    );
    let first = added_id(&copy_seen(&mut daemon, &mut c, b"first"));

    assert_eq!(
        subscribe(&mut c, true),
        SubscribeReply {
            entries: 1,
            clipboard_id: Some(first),
            primary_id: None,
        }
    );
    // Still one stream: the next copy's events arrive once.
    let events = copy_seen(&mut daemon, &mut c, b"second");
    let second = added_id(&events);
    assert_eq!(events.len(), 2, "{events:?}");
    let reply = list(&mut c, None, None);
    assert_eq!(queued(&mut c), [], "events repeated");
    assert_eq!(ids(&reply.entries), [second, first]);

    // An image's thumbnail arrives as an Updated, with its bytes now that `thumbs` is on.
    let png = {
        let img = image::RgbImage::from_pixel(64, 32, image::Rgb([10, 200, 30]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    daemon.copy(&[(PNG, &png)]);
    let (mut image_id, mut thumb) = (None, None);
    while thumb.is_none() {
        match next(&mut c) {
            Event::Added(a) => image_id = Some(a.entry.id),
            Event::Updated(u) if Some(u.entry.id) == image_id => {
                let t = u.entry.types[0].thumb.clone().expect("a thumb");
                if t.state != ThumbState::Pending {
                    thumb = Some(t);
                }
            }
            _ => {}
        }
    }
    let thumb = thumb.unwrap();
    assert_eq!(thumb.state, ThumbState::Ready);
    assert!(thumb.data.as_ref().is_some_and(|d| d.starts_with(&[0xff, 0xd8])), "{thumb:?}");
}
