use std::{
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
    protocol::v1::models::{Event, Formats, List, Paste, Restore, Selection, Subscribe},
};

use crate::{
    history_item::HistoryItem,
    pubsub::{self, Pub, Sub},
};

const PAGE_LEN: u32 = 100;
// connecting is quick or the daemon isn't there
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
// only catches a stuck daemon - a short one under load would start the paging over
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

pub enum ClientCommand {
    SetVisible,
    SetHidden,
    Restore { id: u64 },
    Paste(Paste),
}

pub enum ClientEvent {
    Connected {
        connection_id: u64,
        daemon: Option<String>,
    },
    Disconnected,
    /// the history starts over - pages and changes after this rebuild it
    Reset {
        connection_id: u64,
    },
    /// the next older entries, after everything published so far
    Page {
        connection_id: u64,
        items: Vec<HistoryItem>,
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

    /// Subscribes and pages the whole history from the top.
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

    /// One turn while connected: the events read so far, the next page while paging, then commands.
    fn run_cycle(&mut self, client: &mut Client) -> Result<(), ClientError> {
        while let Some(event) = Self::next_event(client.next_event(Some(Duration::ZERO)))? {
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
        })?;
        Ok(())
    }

    /// A full client queue becomes a `Cleared`: either way the history starts over.
    fn next_event(res: Result<Option<Event>, ClientError>) -> Result<Option<Event>, ClientError> {
        match res {
            Err(ClientError::EventQueueFull) => Ok(Some(Event::Cleared)),
            res => res,
        }
    }

    /// Returns true when it started over.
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
            ClientCommand::Restore { id } => {
                if res.is_ok() {
                    res = Self::restore(client.as_deref_mut(), id, sender);
                }
            }
            ClientCommand::Paste(req) => {
                if res.is_ok() {
                    res = Self::paste(client.as_deref_mut(), &req);
                }
            }
        });
        res
    }

    fn restore(client: Option<&mut Client>, id: u64, sender: &Pub<ClientEvent>) -> Result<(), ClientError> {
        let is_successful = match client {
            Some(c) => {
                let req = Restore {
                    id,
                    selection: Selection::Clipboard,
                    formats: Formats::All,
                    mime: None,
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
