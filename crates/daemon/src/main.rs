#![forbid(unsafe_code)]
mod change_feed;
mod image;
mod index;
mod ipc;
mod jobs;
mod offer;
mod paste_engine;
mod selection;
mod storage;
mod work_queue;

use std::{
    io::{self, Error},
    os::fd::AsFd,
    process::ExitCode,
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use clipleaf_core::{
    WlBufferedStream, WlSessionEvent, WlSessionManager,
    ffi::poll::{PollEvents, PollFd, poll},
    init_logging, log_debug, log_error, log_info, pick_fetch_mimes,
};
use clipleaf_ipc::protocol::{
    handshake::{ErrorCode, ErrorReply},
    v1::models::Restore,
};

use crate::{
    change_feed::ChangeFeed,
    index::{IndexMsg, SnapshotHandle},
    ipc::{
        ipc_requests::{IpcRequest, IpcRequestQueue, ipc_request_channel},
        message_handler::ReplyWaitHandle,
        server::IpcServer,
    },
    jobs::{JobData, JobId, JobList, JobOutcome, JobResult},
    offer::{
        DataOwner, MAX_FETCHED_TYPES, MAX_PENDING_SERVES, RESTORE_ON_CLEAR, RESTORE_ON_START, TRACK_PRIMARY_SELECTION,
        offers_fetch::FetchJobDispatcher,
        serve::{ServeJob, spawn_servers},
    },
    paste_engine::{DEFAULT_TERMINALS, PasteEngine},
    selection::SelectionHandle,
    storage::{
        FsDataStore, MAX_ENTRY_ID,
        wal::log::{LogMsg, Restored, WriteAheadLog},
    },
    work_queue::WorkQueue,
};

const FETCH_IDLE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HISTORY_LIMIT: usize = 100;

struct Daemon {
    seq_counter: u64,
    serve_queue: Arc<WorkQueue<ServeJob>>,
    data_owner: DataOwner,
    session: WlSessionManager,
    jobs: JobList,
    snapshot: SnapshotHandle,
    selection: SelectionHandle,
    index_tx: Sender<IndexMsg>,
    ipc_requests: IpcRequestQueue,
    paste: PasteEngine,
    fetch_dispatcher: FetchJobDispatcher,
    pending_main_fetch: Option<JobId>,
    pending_primary_fetch: Option<JobId>,
    pending_main_restore: Option<JobId>,
    pending_primary_restore: Option<JobId>,
    _server: IpcServer,
    _store: FsDataStore,
}
impl Daemon {
    fn init() -> io::Result<Self> {
        let mut seq_counter: u64 = 1;
        let mut store = FsDataStore::open_data_store_dir(None)?;

        let mut server = match IpcServer::init() {
            Ok(s) => s,
            Err(err) => {
                return Err(io::Error::new(err.kind(), format!("Failed to init IPC server: {}", err)));
            }
        };

        store.lock()?;

        let (log_tx, restored) = match init_wal(&store, &mut seq_counter) {
            Ok(it) => it,
            Err(err) => {
                return Err(io::Error::new(err.kind(), format!("Failed to span WAL: {}", err)));
            }
        };

        let img_queue = Arc::new(WorkQueue::new());
        let serve_queue = Arc::new(WorkQueue::new());

        log_debug!("Spawning serve threads..");
        spawn_servers(serve_queue.clone())?;

        log_debug!("Spawning index..");
        let change_feed = Arc::new(ChangeFeed::default());
        let selection = SelectionHandle::new(change_feed.clone());
        let (ipc_tx, ipc_requests) = ipc_request_channel()?;
        let (index_tx, snapshot) = index::spawn_index(
            MAX_HISTORY_LIMIT,
            log_tx.clone(),
            restored,
            img_queue.clone(),
            store.payloads_dir(),
            change_feed.clone(),
            ipc_tx.clone(),
        )?;

        log_debug!("Spawnig Img processing threads..");
        image::spawn_workers(img_queue.clone(), index_tx.clone(), snapshot.clone())?;

        let data_owner = DataOwner::new();

        let mut stream = WlBufferedStream::connect_from_env()?;
        stream.set_nonblocking_writes();
        let session = WlSessionManager::initialize(stream)?;
        // TODO: read the terminal list from the config file
        let paste = PasteEngine::start(DEFAULT_TERMINALS.map(String::from).to_vec());
        let jobs = JobList::new()?;
        let payloads_dir = store.payloads_dir();

        match server.start(snapshot.clone(), selection.clone(), change_feed, ipc_tx, index_tx.clone()) {
            Ok(s) => s,
            Err(err) => {
                return Err(io::Error::new(err.kind(), format!("Failed to start IPC server: {}", err)));
            }
        };

        Ok(Self {
            data_owner,
            jobs,
            seq_counter,
            serve_queue,
            session,
            snapshot,
            selection,
            fetch_dispatcher: FetchJobDispatcher::new(payloads_dir, index_tx.clone(), FETCH_IDLE_TIMEOUT),
            index_tx,
            ipc_requests,
            paste,
            pending_main_fetch: None,
            pending_main_restore: None,
            pending_primary_fetch: None,
            pending_primary_restore: None,
            _server: server,
            _store: store,
        })
    }

    fn handle_selection_changed(&mut self, first_selection_event: bool, is_primary: bool) {
        log_debug!("Handling selection - is primary: {is_primary}");
        let offer = {
            if !is_primary {
                self.session.get_offer()
            } else {
                self.session.get_primary_offer()
            }
        };
        match offer {
            Some(offer) => {
                if is_primary {
                    self.pending_primary_restore = None;
                } else {
                    self.pending_main_restore = None;
                }
                if self.data_owner.is_ours(offer) {
                    log_debug!("Detected our offer. Skipping.");
                    return;
                }

                if is_primary {
                    self.pending_primary_fetch = None;
                } else {
                    self.pending_main_fetch = None;
                }
                if self.seq_counter >= MAX_ENTRY_ID {
                    log_error!("entry ids exhausted ({MAX_ENTRY_ID}): not recording new copies. This is probably a bug.");
                    self.selection.set(is_primary, None);
                    return;
                }
                let offered_mimes = offer.offered_mime_types();
                let fetch_mimes = pick_fetch_mimes(offered_mimes, MAX_FETCHED_TYPES);
                match self
                    .fetch_dispatcher
                    .start_fetch(&mut self.session, is_primary, fetch_mimes, &mut self.jobs, self.seq_counter)
                {
                    Ok(job_id) => {
                        if job_id.is_none() {
                            self.selection.set(is_primary, None);
                        }
                        *self.pending_fetch(is_primary) = job_id;
                    }
                    Err(e) => {
                        log_error!("Failed to start fetch offer job: {e}");
                        self.selection.set(is_primary, None);
                    }
                }
                self.seq_counter += 1;
            }
            None => {
                let running = self.pending_fetch(is_primary).take();
                self.selection.set(is_primary, None);
                if (first_selection_event && RESTORE_ON_START) || (!first_selection_event && RESTORE_ON_CLEAR) {
                    log_debug!("Restoring last history entry");
                    match running {
                        Some(job_id) if is_primary => self.pending_primary_restore = Some(job_id),
                        Some(job_id) => self.pending_main_restore = Some(job_id),
                        None => self.restore_selection_with_latest(is_primary),
                    }
                }
            }
        }
    }

    fn handle_ipc_requests(&mut self) -> io::Result<()> {
        self.ipc_requests.reset_wait_event()?;
        // checked once for every removal in the queue
        let mut entries_removed = false;
        while let Some(req) = self.ipc_requests.try_next() {
            match req {
                IpcRequest::Restore { id, reply } => self.restore_entry(id, reply),
                IpcRequest::Paste { req, reply } => self.paste.request(&mut self.session, req, reply),
                IpcRequest::EntriesRemoved => entries_removed = true,
            }
        }
        if entries_removed {
            self.drop_removed_selections()?;
        }
        Ok(())
    }

    /// Explicit restore (IPC): own the clipboard with entry "id", then hand the reply to the index,
    /// which sends it after publishing the Touch.
    fn restore_entry(&mut self, id: u64, reply: ReplyWaitHandle<Restore>) {
        let entry = self.snapshot.get_clone().items.iter().find(|i| i.entry.id == id).map(|i| i.entry.clone());
        let Some(entry) = entry else {
            let _ = reply.signal_reply(Err(ErrorReply {
                code: ErrorCode::NotFound,
                message: format!("entry {id} not found"),
            }));
            return;
        };

        // the user's pick wins over a pending restore-on-clear and over the running fetch.
        self.pending_main_restore = None;
        self.pending_main_fetch = None;
        if let Err(e) = self.data_owner.restore(&mut self.session, entry, false) {
            log_error!("Failed to restore entry {id}: {e}");
            let _ = reply.signal_reply(Err(ErrorReply {
                code: ErrorCode::Internal,
                message: format!("restore failed: {e}"),
            }));
            return;
        }
        self.selection.set(false, Some(id));

        if let Err(e) = self.index_tx.send(IndexMsg::Touch {
            id,
            seq: self.seq_counter,
            time_ms: now_ms(),
            reply,
        }) {
            log_error!("Failed sending touch message to index: {e}");
        }
        self.seq_counter += 1;
    }

    // never keep offering a removed entry - offer the newest one left or clear the selection.
    // an app's copy is left alone, only its entry is gone.
    fn drop_removed_selections(&mut self) -> io::Result<()> {
        let snapshot = self.snapshot.get_clone();
        let in_history = |id: u64| snapshot.items.iter().any(|i| i.entry.id == id);
        let selections = self.selection.get();
        for (is_primary, selected) in [(false, selections.clipboard), (true, selections.primary)] {
            if let Some(owned) = self.data_owner.entry_id(is_primary)
                && !in_history(owned)
            {
                match snapshot.items.first().filter(|_| RESTORE_ON_CLEAR) {
                    Some(latest) => match self.data_owner.restore(&mut self.session, latest.entry.clone(), is_primary) {
                        Ok(()) => self.selection.set(is_primary, Some(latest.entry.id)),
                        Err(e) => {
                            log_error!("Failed to restore the latest entry after a removal: {e}");
                            self.data_owner.clear(&mut self.session, is_primary)?;
                            self.selection.set(is_primary, None);
                        }
                    },
                    None => {
                        self.data_owner.clear(&mut self.session, is_primary)?;
                        self.selection.set(is_primary, None);
                    }
                }
            } else if selected.is_some_and(|id| !in_history(id)) {
                self.selection.set(is_primary, None);
            }
        }
        Ok(())
    }

    fn pending_fetch(&mut self, is_primary: bool) -> &mut Option<JobId> {
        if is_primary {
            &mut self.pending_primary_fetch
        } else {
            &mut self.pending_main_fetch
        }
    }

    fn restore_selection_with_latest(&mut self, is_primary: bool) {
        let snapshot = self.snapshot.get_clone();
        let Some(item) = snapshot.items.first() else {
            return;
        };
        match self.data_owner.restore(&mut self.session, item.entry.clone(), is_primary) {
            Ok(()) => self.selection.set(is_primary, Some(item.entry.id)),
            Err(e) => log_error!("Failed to restore selection to last history entry: {e}"),
        }
    }
}

fn main() -> ExitCode {
    init_logging();

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            log_error!("{}", err);
            ExitCode::FAILURE
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn init_wal(store: &FsDataStore, seq_counter: &mut u64) -> io::Result<(Sender<LogMsg>, Restored)> {
    log_debug!("Opening WAL file and restoring..");
    let (log, restored) = WriteAheadLog::open_restore(store.wal_dir(), store.payloads_dir())?;
    *seq_counter = restored.next_seq;
    log_debug!("Spawning WAL..");
    let log_tx = log.start()?;
    Ok((log_tx, restored))
}

fn run() -> io::Result<()> {
    let mut daemon = Daemon::init()?;

    let mut first_selection_event = true;
    let mut first_primary_selection_event = true;
    loop {
        daemon.session.flush()?; // one sendmsg per iteration
        daemon.paste.flush();
        let events = PollEvents::IN
            | if daemon.session.has_pending_writes() {
                PollEvents::OUT
            } else {
                PollEvents::EMPTY
            };
        let input_events = PollEvents::IN
            | if daemon.paste.has_pending_writes() {
                PollEvents::OUT
            } else {
                PollEvents::EMPTY
            };
        let timeout = daemon.paste.next_deadline().map(|d| d.saturating_duration_since(Instant::now()));
        let (wl_events, job_events, ipc_events, input_events) = {
            // Without an input connection the last entry is a placeholder that is not polled.
            let input_fd = daemon.paste.as_fd();
            let mut fds = [
                PollFd::new(daemon.session.as_fd(), events),
                PollFd::new(daemon.jobs.as_fd(), PollEvents::IN),
                PollFd::new(daemon.ipc_requests.as_fd(), PollEvents::IN),
                PollFd::new(input_fd.unwrap_or(daemon.jobs.as_fd()), input_events),
            ];
            let polled = if input_fd.is_some() { fds.len() } else { fds.len() - 1 };
            poll(&mut fds[..polled], timeout)?;
            (fds[0].revents(), fds[1].revents(), fds[2].revents(), fds[3].revents())
        }; // borrow ends before the drain
        if wl_events.has_any(PollEvents::NVAL) {
            return Err(Error::other("wayland socket not open"));
        } // our bug

        if job_events.has_any(PollEvents::NVAL) {
            return Err(Error::other("job efd not open"));
        }
        if ipc_events.has_any(PollEvents::NVAL) {
            return Err(Error::other("ipc request efd not open"));
        }
        if job_events.has_any(PollEvents::IN) {
            daemon.jobs.reset_wait_event()?;
            while let Some(msg) = daemon.jobs.try_next_done() {
                // the selection's fetch is done - it holds the recorded entry, or none if it wasn't recorded.
                // a delete of that entry just before can make it a removed id - harmless, nothing is offered for it.
                let recorded = match &msg.result {
                    JobResult::Done(JobOutcome::Data(JobData::Fetch { entry_id, .. })) => *entry_id,
                    _ => None,
                };
                for is_primary in [false, true] {
                    if daemon.pending_fetch(is_primary).take_if(|id| *id == msg.id).is_some() {
                        daemon.selection.set(is_primary, recorded);
                    }
                }

                if daemon.pending_main_restore.take_if(|id| *id == msg.id).is_some() {
                    daemon.restore_selection_with_latest(false);
                }
                if daemon.pending_primary_restore.take_if(|id| *id == msg.id).is_some() {
                    daemon.restore_selection_with_latest(true);
                }

                match msg.result {
                    JobResult::Done(JobOutcome::Data(JobData::Fetch { types, .. })) => {
                        log_info!("job {}: {types:?} in {:?}", msg.id, msg.elapsed);
                    }
                    JobResult::Done(JobOutcome::Cancelled) => {
                        log_debug!("job {} cancelled", msg.id)
                    }
                    JobResult::Done(JobOutcome::TimedOut) => {
                        log_info!("job {}: source went silent, entry dropped", msg.id)
                    }
                    JobResult::Done(JobOutcome::Failed(e)) => {
                        log_error!("job {} failed: {e}", msg.id)
                    }
                    JobResult::Panicked => log_error!("job {} panicked", msg.id),
                }
            }
        }

        // POLLIN, POLLHUP, POLLERR: drain. HUP/ERR end in Err(UnexpectedEof) from the drain.

        let (mut clipboard_changed, mut primary_changed) = (false, false);
        while let Some(event) = daemon.session.try_next_event()? {
            match event {
                WlSessionEvent::Selection { .. } => {
                    clipboard_changed = true;
                    daemon.serve_queue.retain(|j| j.is_primary);
                }
                WlSessionEvent::PrimarySelection { .. } if TRACK_PRIMARY_SELECTION => {
                    primary_changed = true;
                    daemon.serve_queue.retain(|j| !j.is_primary);
                }
                WlSessionEvent::DataControlSend { source, mime, fd } => {
                    if let Some(job) = daemon.data_owner.on_send(source, &mime, fd)
                        && daemon.serve_queue.try_push(job, MAX_PENDING_SERVES).is_none()
                    {
                        log_debug!(
                            "The limit of pending serve jobs has been reached: {MAX_PENDING_SERVES}. Dropping new jobs until existing jobs drop below the limit."
                        );
                    }
                }
                WlSessionEvent::DataControlCancelled { source } => {
                    daemon.data_owner.on_cancelled(&mut daemon.session, source)?;
                }
                WlSessionEvent::SyncDone { callback_id } => daemon.paste.on_sync_done(callback_id),
                _ => {}
            }
        }

        if clipboard_changed {
            daemon.handle_selection_changed(first_selection_event, false);
            first_selection_event = false;
        }
        if primary_changed {
            daemon.handle_selection_changed(first_primary_selection_event, true);
            first_primary_selection_event = false;
        }

        if input_events.has_any(PollEvents::IN | PollEvents::ERR | PollEvents::HUP | PollEvents::NVAL) {
            daemon.paste.handle_events();
        }
        daemon.paste.on_timeout(Instant::now());

        if ipc_events.has_any(PollEvents::IN) {
            daemon.handle_ipc_requests()?;
        }
    }
}
