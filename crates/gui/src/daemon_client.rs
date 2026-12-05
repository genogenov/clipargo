use std::{
    fmt::Debug,
    io,
    os::fd::AsFd,
    path::PathBuf,
    thread::{self, JoinHandle},
    time::Duration,
};

use clipleaf_core::{
    ffi::poll::{PollEvents, PollFd, poll},
    log_debug, log_error, log_info,
};
use clipleaf_ipc::{
    client::{Client, error::ClientError},
    protocol::{
        Request,
        v1::models::{Clear, Delete, Event, Kind, List, Paste, Pin, Restore, Selection, Subscribe},
    },
};

use crate::{
    history_item::HistoryItem,
    pubsub::{self, Pub, Sub},
    ui::pages::PAGE_LEN,
};

// connecting is quick or the daemon isn't there
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
// only catches a stuck daemon - a short one under load would start the paging over
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
// more events than this in one read means we're behind: reloading the history is cheaper than applying them
const MAX_DRAIN_EVENTS: usize = 512;

pub enum ClientCommand {
    SetVisible,
    SetHidden,
    /// `kind` None: every stored type
    Restore {
        id: u64,
        kind: Option<Kind>,
    },
    Paste(Paste),
    Pin {
        id: u64,
        pinned: bool,
    },
    Delete {
        id: u64,
    },
    Clear,
}

pub enum ClientEvent {
    Connected {
        connection_id: u64,
        daemon: Option<String>,
    },
    Disconnected,
    Reset {
        connection_id: u64,
    },
    Page {
        connection_id: u64,
        items: Vec<HistoryItem>,
        // entries after this page not fetched yet
        remaining: u64,
    },
    Added {
        connection_id: u64,
        item: HistoryItem,
    },
    Updated {
        connection_id: u64,
        item: HistoryItem,
    },
    Removed {
        connection_id: u64,
        id: u64,
    },
    Restored {
        is_successful: bool,
    },
}

pub struct DaemonClient {
    connection_id: u64,
    cmd_receiver: Sub<ClientCommand>,
    ev_sender: Pub<ClientEvent>,
    socket_path: PathBuf,
    visible: bool,
    // the seq the next page starts below; None once every page is in
    next_page: Option<u64>,
    // the last failed connect, logged once - the retries only log a different error
    connect_error: Option<String>,
}

impl DaemonClient {
    pub fn new(cmd_receiver: Sub<ClientCommand>) -> io::Result<(Self, Sub<ClientEvent>)> {
        let (ev_pub, ev_sub) = pubsub::channel(32)?;
        Ok((
            Self {
                connection_id: 0,
                cmd_receiver,
                ev_sender: ev_pub,
                visible: false,
                socket_path: clipleaf_ipc::default_socket_path()?,
                next_page: None,
                connect_error: None,
            },
            ev_sub,
        ))
    }

    fn run(mut self) {
        let mut client = None;
        loop {
            if let Err(e) = self.run_loop(&mut client) {
                log_error!("DaemonClient encountered an error: {e}. Stopping worker thread.");
                break;
            }
        }
    }

    fn run_loop(&mut self, client: &mut Option<Client>) -> Result<(), ClientError> {
        loop {
            if client.is_none() {
                *client = self.connect()?;
            }

            let res = match client.as_mut() {
                Some(c) => self.run_cycle(c),
                None => self.wait_for_commands(),
            };

            if let Err(e) = res {
                log_error!("Error while talking to the daemon: {e}");
                *client = None;
                self.ev_sender.publish(ClientEvent::Disconnected)?;
            }
        }
    }

    fn connect(&mut self) -> Result<Option<Client>, ClientError> {
        let mut client = match Client::connect_handshake(&self.socket_path, 4096, 64 * 1024, Some(CONNECT_TIMEOUT)) {
            Ok(client) => client,
            Err(e) => {
                let e = e.to_string();
                if self.connect_error.as_ref() != Some(&e) {
                    log_error!("Failed to connect to daemon: {e}. Retrying...");
                    self.connect_error = Some(e);
                }
                self.ev_sender.publish(ClientEvent::Disconnected)?;
                return Ok(None);
            }
        };
        if self.connect_error.take().is_some() {
            log_info!("Connected to daemon.");
        }
        if let Err(e) = client.set_call_timeout(Some(CALL_TIMEOUT)) {
            log_error!("Failed to set the call timeout: {e}");
            self.ev_sender.publish(ClientEvent::Disconnected)?;
            return Ok(None);
        }
        self.connection_id = self.connection_id.wrapping_add(1);
        self.ev_sender.publish(ClientEvent::Connected {
            connection_id: self.connection_id,
            daemon: client.daemon_name().map(|s| s.to_string()),
        })?;
        match self.reset_subscription(&mut client) {
            Ok(()) => Ok(Some(client)),
            Err(e) => {
                log_error!("Subscribe after connect failed: {e}");
                self.ev_sender.publish(ClientEvent::Disconnected)?;
                Ok(None)
            }
        }
    }

    fn reset_subscription(&mut self, client: &mut Client) -> Result<(), ClientError> {
        client.call(&Subscribe { thumbs: true })?;
        // whatever came before the reply is already in its baseline
        client.discard_queued_events();
        self.next_page = Some(u64::MAX);
        self.ev_sender.publish(ClientEvent::Reset {
            connection_id: self.connection_id,
        })?;
        Ok(())
    }

    fn run_cycle(&mut self, client: &mut Client) -> Result<(), ClientError> {
        let mut drained = 0;
        while let Some(event) = Self::next_event(client.next_event(Some(Duration::ZERO)))? {
            drained += 1;
            if drained > MAX_DRAIN_EVENTS {
                self.reset_subscription(client)?;
                break;
            }
            self.publish_event(client, event)?;
        }

        // don't wait while paging - after the last page too, events read with its reply are still queued
        let timeout = self.next_page.map(|_| Duration::ZERO);
        if let Some(before_seq) = self.next_page {
            self.fetch_page(client, before_seq)?;
        }

        let mut fds = [
            PollFd::new(self.cmd_receiver.fd(), PollEvents::IN),
            PollFd::new(client.as_fd(), PollEvents::IN),
        ];
        poll(&mut fds, timeout)?;
        if fds[0].revents().has_any(PollEvents::IN) {
            self.handle_commands(Some(client))?;
        }
        Ok(())
    }

    fn wait_for_commands(&mut self) -> Result<(), ClientError> {
        let mut fds = [PollFd::new(self.cmd_receiver.fd(), PollEvents::IN)];
        // retry while hidden too - the history should be ready by the first show
        let timeout = Duration::from_secs(if self.visible { 1 } else { 5 });
        poll(&mut fds, Some(timeout))?;
        if fds[0].revents().has_any(PollEvents::IN) {
            self.handle_commands(None)?;
        }
        Ok(())
    }

    fn fetch_page(&mut self, client: &mut Client, before_seq: u64) -> Result<(), ClientError> {
        let reply = client.call(&List {
            query: None,
            before_seq: Some(before_seq),
            limit: Some(PAGE_LEN),
            thumbs: true,
        })?;
        // events that came before the reply go first, the page is never older than them
        while let Some(event) = Self::next_event(client.next_queued_event())? {
            if self.publish_event(client, event)? {
                // started over - this page is stale
                return Ok(());
            }
        }
        self.next_page = match reply.entries.last() {
            Some(last) if reply.remaining > 0 => Some(last.seq),
            _ => None,
        };
        self.ev_sender.publish(ClientEvent::Page {
            connection_id: self.connection_id,
            items: reply.entries.into_iter().map(HistoryItem::with_search_text).collect(),
            remaining: reply.remaining,
        })?;
        Ok(())
    }

    fn next_event(res: Result<Option<Event>, ClientError>) -> Result<Option<Event>, ClientError> {
        match res {
            Err(ClientError::EventQueueFull) => Ok(Some(Event::Cleared)),
            res => res,
        }
    }

    fn publish_event(&mut self, client: &mut Client, event: Event) -> Result<bool, ClientError> {
        let connection_id = self.connection_id;
        let ev = match event {
            // a page still to come has the entry, and is newer than this event
            Event::Added(m) if self.next_page.is_some_and(|before| m.entry.seq < before) => return Ok(false),
            Event::Updated(m) if self.next_page.is_some_and(|before| m.entry.seq < before) => return Ok(false),
            Event::Added(m) => ClientEvent::Added {
                connection_id,
                item: HistoryItem::with_search_text(m.entry),
            },
            Event::Updated(m) => ClientEvent::Updated {
                connection_id,
                item: HistoryItem::with_search_text(m.entry),
            },
            Event::Removed(m) => ClientEvent::Removed { connection_id, id: m.id },
            Event::SelectionChanged(_) => return Ok(false),
            Event::Cleared => {
                self.reset_subscription(client)?;
                return Ok(true);
            }
        };
        self.ev_sender.publish(ev)?;
        Ok(false)
    }

    fn handle_commands(&mut self, mut client: Option<&mut Client>) -> Result<(), ClientError> {
        let mut res = Ok(());
        let (visible, sender) = (&mut self.visible, &self.ev_sender);
        self.cmd_receiver.recv_all(|c| match c {
            ClientCommand::SetVisible => *visible = true,
            ClientCommand::SetHidden => *visible = false,
            ClientCommand::Restore { id, kind } => {
                if res.is_ok() {
                    res = Self::restore(client.as_deref_mut(), id, kind, sender);
                }
            }
            ClientCommand::Paste(req) => {
                if res.is_ok() {
                    res = Self::paste(client.as_deref_mut(), &req);
                }
            }
            ClientCommand::Pin { id, pinned } => {
                if res.is_ok() {
                    res = Self::change_history(client.as_deref_mut(), &Pin { id, pinned });
                }
            }
            ClientCommand::Delete { id } => {
                if res.is_ok() {
                    res = Self::change_history(client.as_deref_mut(), &Delete { id });
                }
            }
            ClientCommand::Clear => {
                if res.is_ok() {
                    res = Self::change_history(client.as_deref_mut(), &Clear { include_pinned: false });
                }
            }
        });
        res
    }

    fn restore(client: Option<&mut Client>, id: u64, kind: Option<Kind>, sender: &Pub<ClientEvent>) -> Result<(), ClientError> {
        let is_successful = match client {
            Some(c) => {
                let req = Restore {
                    id,
                    selection: Selection::Clipboard,
                    kind,
                };
                match c.call(&req) {
                    Ok(_) => true,
                    Err(ClientError::ResponseError(e)) => {
                        log_error!("Restore of entry {id} failed: {e}");
                        false
                    }
                    Err(e) => return Err(e),
                }
            }
            None => {
                log_debug!("Dropping restore of entry {id}: not connected");
                false
            }
        };
        sender.publish(ClientEvent::Restored { is_successful })?;
        Ok(())
    }

    // the events bring the change to the list
    fn change_history<R: Request + Debug>(client: Option<&mut Client>, req: &R) -> Result<(), ClientError> {
        let Some(c) = client else {
            log_debug!("Dropping {req:?}: not connected");
            return Ok(());
        };
        match c.call(req) {
            Ok(_) => Ok(()),
            // e.g. removed by another client in between
            Err(ClientError::ResponseError(e)) => {
                log_error!("{req:?} failed: {e}");
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn paste(client: Option<&mut Client>, req: &Paste) -> Result<(), ClientError> {
        let Some(c) = client else {
            log_debug!("Dropping paste: not connected");
            return Ok(());
        };
        match c.call(req) {
            Ok(reply) => log_debug!("Pasted with {:?} into {:?}", reply.shortcut, reply.app_id),
            // An older daemon answers "unknown_request", a compositor without a virtual keyboard "unavailable".
            Err(ClientError::ResponseError(e)) => log_debug!("Paste not done: {e}"),
            Err(e) => return Err(e),
        }
        Ok(())
    }
}

pub fn spawn_client_worker(client: DaemonClient) -> io::Result<JoinHandle<()>> {
    thread::Builder::new().name("daemon-client".into()).spawn(move || {
        client.run();
    })
}

#[cfg(test)]
mod tests {
    //! The worker against a fake daemon on a Unix socket in a temp dir, speaking the real codec.
    //! After the handshake the test thread drives both ends: the fake daemon's frames are
    //! written before the worker's call, which reads them from the socket.

    use std::{
        io::Write,
        os::unix::net::{UnixListener, UnixStream},
        path::PathBuf,
        sync::{
            atomic::{AtomicU32, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };

    use clipleaf_ipc::{
        frame::frame_reader::FrameReader,
        protocol::{
            Message,
            codec::{decode_body, encode_frame},
            handshake::{ErrorCode, ErrorReply, Hello, HelloReply},
            header::MAX_FRAME_LEN,
            v1::models::{Added, ClearReply, Cleared, DeleteReply, EntrySummary, Kind, ListReply, Removed, SubscribeReply, TypeSummary, Updated},
        },
    };

    use super::*;

    /// Hang guard for the fake daemon's blocking reads.
    const GUARD: Duration = Duration::from_secs(5);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            // Short: the socket path must fit in sun_path.
            let path = std::env::temp_dir().join(format!("cl-gui-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn frame<T: Message>(req_id: u32, msg: &T) -> Vec<u8> {
        let mut buf = Vec::new();
        encode_frame(req_id, msg, &mut buf, MAX_FRAME_LEN).unwrap();
        buf
    }

    /// The daemon end of the worker's connection.
    struct Peer {
        stream: UnixStream,
        reader: FrameReader,
    }

    impl Peer {
        fn recv<T: Message>(&mut self) -> (u32, T) {
            loop {
                if let Some(res) = self.reader.next_frame() {
                    let (h, body) = res.expect("a frame from the worker");
                    assert_eq!(h.msg_type, T::TYPE);
                    return (h.req_id, decode_body::<T>(body).unwrap());
                }
                assert!(
                    self.reader.fill_from(&mut self.stream).expect("read (hang guard?)") > 0,
                    "the worker hung up"
                );
            }
        }

        fn send(&mut self, bytes: &[u8]) {
            self.stream.write_all(bytes).unwrap();
        }
    }

    struct Fixture {
        worker: DaemonClient,
        client: Client,
        peer: Peer,
        events: Sub<ClientEvent>,
        commands: Pub<ClientCommand>,
        _dir: TempDir,
    }

    /// A worker connected through its own `connect` (handshake, `Subscribe`): it is paging from
    /// the top, and the next request id is 3.
    fn connected() -> Fixture {
        let dir = TempDir::new();
        let path = dir.0.join("d.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let daemon = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(GUARD)).unwrap();
            let mut peer = Peer {
                stream,
                reader: FrameReader::new(4096, MAX_FRAME_LEN as usize),
            };
            let (id, _) = peer.recv::<Hello>();
            let mut out = frame(
                id,
                &HelloReply {
                    version: 1,
                    features: vec![],
                    daemon: Some("fake".into()),
                },
            );
            out.extend(frame(
                id + 1,
                &SubscribeReply {
                    entries: 10,
                    clipboard_id: None,
                    primary_id: None,
                },
            ));
            peer.send(&out);
            peer
        });
        let (commands, cmd_receiver) = pubsub::channel(8).unwrap();
        let (ev_sender, events) = pubsub::channel(4096).unwrap();
        let mut worker = DaemonClient {
            connection_id: 0,
            cmd_receiver,
            ev_sender,
            socket_path: path,
            visible: false,
            next_page: None,
            connect_error: None,
        };
        let client = worker.connect().unwrap().expect("connected");
        let mut peer = daemon.join().unwrap();
        let (id, sub) = peer.recv::<Subscribe>();
        assert_eq!((id, sub.thumbs), (2, true));
        assert_eq!(worker.next_page, Some(u64::MAX));
        Fixture {
            worker,
            client,
            peer,
            events,
            commands,
            _dir: dir,
        }
    }

    fn entry(id: u64, seq: u64) -> EntrySummary {
        EntrySummary {
            id,
            seq,
            time_ms: 1_700_000_000_000 + seq,
            pinned: false,
            types: vec![TypeSummary {
                mime: "text/plain;charset=utf-8".into(),
                size: 5,
                kind: Kind::Text,
                thumb: None,
                file_count: None,
                preview: format!("e{id}s{seq}").into_bytes(),
            }],
            score: None,
            file_op: None,
        }
    }

    /// A page of entries with id = seq, newest first.
    fn page(req_id: u32, seqs: &[u64], remaining: u64) -> Vec<u8> {
        frame(
            req_id,
            &ListReply {
                entries: seqs.iter().map(|&s| entry(s, s)).collect(),
                total: seqs.len() as u64 + remaining,
                remaining,
            },
        )
    }

    /// What the worker published so far, as short strings.
    fn published(events: &Sub<ClientEvent>) -> Vec<String> {
        let mut out = Vec::new();
        events.recv_all(|ev| {
            out.push(match ev {
                ClientEvent::Connected { connection_id, .. } => format!("Connected {connection_id}"),
                ClientEvent::Disconnected => "Disconnected".into(),
                ClientEvent::Reset { connection_id } => format!("Reset {connection_id}"),
                ClientEvent::Page { items, remaining, .. } => {
                    let ids: Vec<String> = items.iter().map(|i| i.summary.id.to_string()).collect();
                    format!("Page [{}] +{remaining}", ids.join(" "))
                }
                ClientEvent::Added { item, .. } => format!("Added {}@{}", item.summary.id, item.summary.seq),
                ClientEvent::Updated { item, .. } => format!("Updated {}@{}", item.summary.id, item.summary.seq),
                ClientEvent::Removed { id, .. } => format!("Removed {id}"),
                ClientEvent::Restored { is_successful } => format!("Restored {is_successful}"),
            })
        });
        out
    }

    #[test]
    fn changes_to_entries_a_page_still_has_to_bring_are_dropped_and_the_page_brings_them_once() {
        let mut f = connected();
        // Before the first page every entry is still to come.
        let mut out = frame(0, &Added { entry: entry(9, 9) });
        out.extend(page(3, &[10, 9, 8], 7));
        f.peer.send(&out);
        f.worker.fetch_page(&mut f.client, u64::MAX).unwrap();
        let (_, list) = f.peer.recv::<List>();
        assert_eq!((list.before_seq, list.limit, list.thumbs), (Some(u64::MAX), Some(PAGE_LEN), true));
        assert_eq!(f.worker.next_page, Some(8));

        // A same-seq Updated of an unfetched entry (a thumbnail, say) is left to its page; a new
        // entry and a fetched one moved to the top are above the cursor and go through.
        let mut out = frame(0, &Updated { entry: entry(5, 5) });
        out.extend(frame(0, &Added { entry: entry(11, 11) }));
        out.extend(frame(0, &Updated { entry: entry(9, 12) }));
        out.extend(page(4, &[7, 6, 5, 4, 3, 2, 1], 0));
        f.peer.send(&out);
        f.worker.fetch_page(&mut f.client, 8).unwrap();
        assert_eq!(f.peer.recv::<List>().1.before_seq, Some(8));
        assert_eq!(f.worker.next_page, None);

        // Once every page is in, nothing is left to a page.
        let ev = Event::Updated(Updated { entry: entry(2, 2) });
        assert!(!f.worker.publish_event(&mut f.client, ev).unwrap());
        assert_eq!(
            published(&f.events),
            [
                "Connected 1",
                "Reset 1",
                "Page [10 9 8] +7",
                "Added 11@11",
                "Updated 9@12",
                "Page [7 6 5 4 3 2 1] +0",
                "Updated 2@2",
            ]
        );
    }

    #[test]
    fn an_event_read_with_the_last_page_is_published_without_more_socket_activity() {
        let Fixture {
            mut worker,
            mut client,
            mut peer,
            events,
            commands,
            _dir,
        } = connected();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        // Answers the page with the reply and an event in one write. Wakes the worker after GUARD
        // only so a worker that waits for more fails instead of hanging.
        let daemon = thread::spawn(move || {
            let (id, _) = peer.recv::<List>();
            let mut out = page(id, &[2, 1], 0);
            out.extend(frame(0, &Added { entry: entry(3, 3) }));
            peer.send(&out);
            let woken = done_rx.recv_timeout(GUARD).is_err();
            if woken {
                peer.send(&frame(0, &Removed { id: 999 }));
            }
            (peer, woken)
        });
        worker.run_cycle(&mut client).unwrap();
        let _ = done_tx.send(());
        let (_peer, woken) = daemon.join().unwrap();
        assert!(!woken, "the worker waited for socket activity with an event already read");

        // The next turn publishes it (a command wakes that turn's wait).
        commands.publish(ClientCommand::SetVisible).unwrap();
        worker.run_cycle(&mut client).unwrap();
        assert_eq!(published(&events), ["Connected 1", "Reset 1", "Page [2 1] +0", "Added 3@3"]);
    }

    #[test]
    fn a_cleared_while_paging_starts_over_from_the_top_and_drops_the_stale_page() {
        let mut f = connected();
        f.peer.send(&page(3, &[10, 9, 8], 7));
        f.worker.fetch_page(&mut f.client, u64::MAX).unwrap();
        f.peer.recv::<List>();

        // Cleared before the next page's reply, and the reply to the Subscribe the worker sends.
        let mut out = frame(0, &Cleared {});
        out.extend(page(4, &[7, 6, 5], 4));
        out.extend(frame(
            5,
            &SubscribeReply {
                entries: 2,
                clipboard_id: None,
                primary_id: None,
            },
        ));
        f.peer.send(&out);
        f.worker.fetch_page(&mut f.client, 8).unwrap();
        assert_eq!(f.peer.recv::<List>().1.before_seq, Some(8));
        assert_eq!(f.peer.recv::<Subscribe>(), (5, Subscribe { thumbs: true }));
        assert_eq!(f.worker.next_page, Some(u64::MAX));

        f.peer.send(&page(6, &[12, 11], 0));
        f.worker.fetch_page(&mut f.client, f.worker.next_page.unwrap()).unwrap();
        assert_eq!(f.peer.recv::<List>().1.before_seq, Some(u64::MAX));
        assert_eq!(
            published(&f.events),
            ["Connected 1", "Reset 1", "Page [10 9 8] +7", "Reset 1", "Page [12 11] +0"]
        );
    }

    /// `n` removals, all in the socket before the worker reads.
    fn removals(n: u64) -> (Vec<u8>, Vec<String>) {
        let mut out = Vec::new();
        for id in 0..n {
            out.extend(frame(0, &Removed { id }));
        }
        (out, (0..n).map(|id| format!("Removed {id}")).collect())
    }

    #[test]
    fn more_events_waiting_than_the_drain_limit_start_over_instead_of_applying_the_rest() {
        let mut f = connected();
        f.worker.next_page = None; // every page is in
        let (mut out, removed) = removals(MAX_DRAIN_EVENTS as u64 + 1);
        out.extend(frame(
            3,
            &SubscribeReply {
                entries: 2,
                clipboard_id: None,
                primary_id: None,
            },
        ));
        out.extend(page(4, &[2, 1], 0));
        f.peer.send(&out);
        // wakes the turn's wait if the worker doesn't start over
        f.commands.publish(ClientCommand::SetVisible).unwrap();
        f.worker.run_cycle(&mut f.client).unwrap();

        assert_eq!(f.peer.recv::<Subscribe>(), (3, Subscribe { thumbs: true }));
        assert_eq!(f.peer.recv::<List>().1.before_seq, Some(u64::MAX));
        let mut expected = vec!["Connected 1".to_string(), "Reset 1".into()];
        expected.extend_from_slice(&removed[..MAX_DRAIN_EVENTS]);
        expected.extend(["Reset 1".into(), "Page [2 1] +0".into()]);
        assert_eq!(published(&f.events), expected);
    }

    #[test]
    fn events_up_to_the_drain_limit_are_all_applied() {
        let mut f = connected();
        f.worker.next_page = None;
        let (out, removed) = removals(MAX_DRAIN_EVENTS as u64);
        f.peer.send(&out);
        f.commands.publish(ClientCommand::SetVisible).unwrap();
        f.worker.run_cycle(&mut f.client).unwrap();

        let mut expected = vec!["Connected 1".to_string(), "Reset 1".into()];
        expected.extend(removed);
        assert_eq!(published(&f.events), expected);
        // and no new Subscribe
        f.peer.stream.set_nonblocking(true).unwrap();
        let err = f.peer.reader.fill_from(&mut f.peer.stream).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    }

    #[test]
    fn a_full_client_queue_starts_over_like_cleared() {
        let mut f = connected();
        let mut out = Vec::new();
        for id in 0..1025 {
            out.extend(frame(0, &Removed { id }));
        }
        out.extend(page(3, &[10, 9, 8], 7));
        out.extend(frame(
            4,
            &SubscribeReply {
                entries: 3,
                clipboard_id: None,
                primary_id: None,
            },
        ));
        f.peer.send(&out);
        f.worker.fetch_page(&mut f.client, u64::MAX).unwrap();
        f.peer.recv::<List>();
        assert_eq!(f.peer.recv::<Subscribe>().0, 4);
        assert_eq!(f.worker.next_page, Some(u64::MAX));
        assert_eq!(published(&f.events), ["Connected 1", "Reset 1", "Reset 1"]);
    }

    #[test]
    fn history_commands_are_sent_as_their_requests_and_an_error_reply_keeps_the_connection() {
        let mut f = connected();
        f.worker.next_page = None; // every page is in
        let mut out = frame(
            3,
            &ErrorReply {
                code: ErrorCode::NotFound,
                message: "entry 7 not found".into(),
            },
        );
        out.extend(frame(4, &DeleteReply {}));
        out.extend(frame(5, &ClearReply { removed: 2 }));
        f.peer.send(&out);
        f.commands.publish(ClientCommand::Pin { id: 7, pinned: true }).unwrap();
        f.commands.publish(ClientCommand::Delete { id: 8 }).unwrap();
        f.commands.publish(ClientCommand::Clear).unwrap();

        // a not_found (removed by another client in between) is not a broken connection
        f.worker.handle_commands(Some(&mut f.client)).unwrap();
        assert_eq!(f.peer.recv::<Pin>(), (3, Pin { id: 7, pinned: true }));
        assert_eq!(f.peer.recv::<Delete>(), (4, Delete { id: 8 }));
        assert_eq!(f.peer.recv::<Clear>(), (5, Clear { include_pinned: false }));
        // the daemon's events bring the changes
        assert_eq!(published(&f.events), ["Connected 1", "Reset 1"]);
    }
}
