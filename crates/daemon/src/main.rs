#![forbid(unsafe_code)]
mod change_feed;
mod config;
mod image;
mod index;
mod ipc;
mod jobs;
mod keymap_util;
mod offer;
mod paste_engine;
mod sd_notify;
mod selection;
mod storage;
mod thread_util;
mod work_queue;

use std::{
    env,
    fs::File,
    io::{self, Error, ErrorKind},
    os::{fd::AsFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use clipargo_core::{
    ContentKind, WlBufferedStream, WlSessionEvent, WlSessionManager,
    ffi::{
        event_fd::EventFd,
        poll::{PollEvents, PollFd, poll},
        process::raise_nofile_limit,
        process_signal::{self, SIGHUP, SIGINT, SIGTERM},
    },
    init_logging, install_panic_logger, log_debug, log_error, log_info, log_warn, pick_fetch_mimes,
};
use clipargo_ipc::protocol::{
    handshake::{ErrorCode, ErrorReply},
    v1::models::Restore,
};

use crate::{
    change_feed::ChangeFeed,
    config::Config,
    index::{IndexMsg, SnapshotHandle},
    ipc::{
        ipc_requests::{IpcRequest, IpcRequestQueue, ipc_request_channel},
        message_handler::ReplyWaitHandle,
        server::IpcServer,
    },
    jobs::{JobData, JobId, JobList, JobOutcome, JobResult},
    offer::{
        DataOwner, MAX_FETCHED_TYPES, MAX_PENDING_SERVES,
        offers_fetch::FetchJobDispatcher,
        serve::{ServeJob, spawn_servers},
    },
    paste_engine::{PasteEngine, PasteSettings},
    selection::SelectionHandle,
    storage::{
        FsDataStore, MAX_ENTRY_ID,
        wal::log::{LogMsg, Restored, WriteAheadLog},
    },
    work_queue::WorkQueue,
};

const WAL_DONE_DEADLINE: Duration = Duration::from_secs(5);

const RELOAD_DEBOUNCE: Duration = Duration::from_millis(1500);

// systemd doesnt restart on EXIT_USAGE, EXIT_UNAVAILABLE and EXIT_CONFIG
const EXIT_USAGE: u8 = 64;
const EXIT_UNAVAILABLE: u8 = 69;
const EXIT_SOFTWARE: u8 = 70;
const EXIT_CONFIG: u8 = 78;

enum Stop {
    Signal(i32),
    // a thread the daemon cant run without ended - logged where it happened
    Internal,
    // SIGHUP
    Reload,
}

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
    restore_on_start: bool,
    restore_on_clear: bool,
    track_primary: bool,
    record_passwords: bool,
    reload_at: Option<Instant>,
    process_signal_efd: &'static EventFd,
    wal_done: Receiver<()>,
    server: IpcServer,
    _store: FsDataStore,
}
impl Daemon {
    fn init(config: &Config, process_signal_efd: &'static EventFd) -> io::Result<Self> {
        let mut seq_counter: u64 = 1;
        let mut store = FsDataStore::open_data_store_dir(None)?;

        let mut server = match IpcServer::init() {
            Ok(s) => s,
            Err(err) => {
                return Err(io::Error::new(err.kind(), format!("Failed to init IPC server: {}", err)));
            }
        };

        store.lock()?;

        let (log_tx, wal_done, restored) = match init_wal(&store, &mut seq_counter) {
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
            config.history.limit.get() as usize,
            log_tx.clone(),
            restored,
            img_queue.clone(),
            store.payloads_dir(),
            change_feed.clone(),
            ipc_tx.clone(),
        )?;

        log_debug!("Spawnig Img processing threads..");
        image::spawn_workers(
            img_queue.clone(),
            index_tx.clone(),
            snapshot.clone(),
            config.thumbnails.quality.get() as u8,
        )?;

        let data_owner = DataOwner::new();

        let mut stream = WlBufferedStream::connect_from_env()?;
        stream.set_nonblocking_writes();
        let session = WlSessionManager::initialize(stream)?;
        let track_primary = config.history.track_primary && session.supports_primary_selection();
        if config.history.track_primary && !track_primary {
            log_warn!("This compositor does not support primary selection.");
        }
        let paste = PasteEngine::start(PasteSettings {
            terminals: config.paste.all_terminals(),
            unknown_app: config.paste.unknown_app,
            v_keycode: config.paste.v_keycode.get(),
            ctrl_keycode: config.paste.ctrl_keycode.map(|k| k.get()),
            shift_keycode: config.paste.shift_keycode.map(|k| k.get()),
            num_lock_mask: config.paste.num_lock_mask,
            delay: Duration::from_millis(config.paste.delay_ms.get().into()),
        });
        let jobs = JobList::new()?;
        let payloads_dir = store.payloads_dir();

        match server.start(
            snapshot.clone(),
            selection.clone(),
            change_feed,
            ipc_tx,
            index_tx.clone(),
            config.ipc.max_connections.get() as usize,
        ) {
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
            fetch_dispatcher: FetchJobDispatcher::new(
                payloads_dir,
                index_tx.clone(),
                config.recording.idle_timeout(),
                config.storage.inline_max_bytes.get() as usize,
            ),
            index_tx,
            ipc_requests,
            paste,
            pending_main_fetch: None,
            pending_main_restore: None,
            pending_primary_fetch: None,
            pending_primary_restore: None,
            restore_on_start: config.history.restore_on_start,
            restore_on_clear: config.history.restore_on_clear,
            track_primary,
            record_passwords: config.recording.record_passwords,
            reload_at: None,
            process_signal_efd,
            wal_done,
            server,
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
                let fetch_mimes = pick_fetch_mimes(offered_mimes, MAX_FETCHED_TYPES, self.record_passwords);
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
                if (first_selection_event && self.restore_on_start) || (!first_selection_event && self.restore_on_clear) {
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
                IpcRequest::Restore { id, kind, reply } => self.restore_entry(id, kind, reply),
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
    fn restore_entry(&mut self, id: u64, kind: Option<ContentKind>, reply: ReplyWaitHandle<Restore>) {
        let entry = self.snapshot.get_clone().items.iter().find(|i| i.entry.id == id).map(|i| i.entry.clone());
        let Some(entry) = entry else {
            let _ = reply.signal_reply(Err(ErrorReply {
                code: ErrorCode::NotFound,
                message: format!("entry {id} not found"),
            }));
            return;
        };
        if let Some(kind) = kind
            && !entry.types.iter().any(|t| ContentKind::from_mime(&t.mime) == Some(kind))
        {
            let _ = reply.signal_reply(Err(ErrorReply {
                code: ErrorCode::NotFound,
                message: format!("entry {id} has no {kind:?} type"),
            }));
            return;
        }

        // the user's pick wins over a pending restore-on-clear and over the running fetch.
        self.pending_main_restore = None;
        self.pending_main_fetch = None;
        if let Err(e) = self.data_owner.restore(&mut self.session, entry, kind, false) {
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
                match snapshot.items.first().filter(|_| self.restore_on_clear) {
                    Some(latest) => match self.data_owner.restore(&mut self.session, latest.entry.clone(), None, is_primary) {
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
        match self.data_owner.restore(&mut self.session, item.entry.clone(), None, is_primary) {
            Ok(()) => self.selection.set(is_primary, Some(item.entry.id)),
            Err(e) => log_error!("Failed to restore selection to last history entry: {e}"),
        }
    }

    /// IPC stops first, so no change races the last WAL writes. The WAL is synced last, and compacted
    /// if a delete or clear is pending.
    /// `stopping` tells systemd the service is going away.
    /// Returns the runtime lock: the caller drops it last, so a free lock means everything is released.
    fn shutdown(self, stopping: bool) -> Option<File> {
        // the threads that end now are not failures
        thread_util::mark_shutting_down();
        if stopping {
            sd_notify::notify(sd_notify::State::Stopping);
        }
        let Daemon {
            mut server,
            session,
            paste,
            index_tx,
            wal_done,
            ..
        } = self;
        let runtime_lock = server.take_runtime_lock();
        server.shutdown();

        // our sources go with the connection - the selection is empty until the next start restores it
        drop(paste);
        drop(session);

        if index_tx.send(IndexMsg::Shutdown).is_err() {
            log_warn!("The index had already ended");
        }
        match wal_done.recv_timeout(WAL_DONE_DEADLINE) {
            Err(RecvTimeoutError::Timeout) => log_warn!("The WAL did not finish within {WAL_DONE_DEADLINE:?}"),
            _ => log_debug!("WAL synced"),
        }
        runtime_lock
    }
}

const USAGE: &str = "usage: clipargod [--config <path>] [-h | --help] [-V | --version]";

fn main() -> ExitCode {
    init_logging();
    install_panic_logger();

    let process_signal_efd = match process_signal::install_signals(&[SIGHUP]) {
        Ok(process_signal_efd) => process_signal_efd,
        Err(e) => {
            log_error!("Failed to install the SIGHUP handler: {e}");
            return ExitCode::FAILURE;
        }
    };
    let config_path = match config_path_arg() {
        Ok(path) => path,
        Err(ArgsExit::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(ArgsExit::Version) => {
            println!("{}", clipargo_core::version_line!());
            return ExitCode::SUCCESS;
        }
        Err(ArgsExit::Usage(e)) => {
            log_error!("{e}\n{USAGE}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let config = match config::load(config_path.as_deref()) {
        Ok(config) => config,
        Err(e) => {
            log_error!("{e}");
            return ExitCode::from(EXIT_CONFIG);
        }
    };
    match raise_nofile_limit() {
        Ok((before, after)) if before < after => log_debug!("Open file limit raised from {before} to {after}"),
        Ok(_) => {}
        Err(e) => log_warn!("Could not raise the open file limit: {e}"),
    }
    let mut daemon = match Daemon::init(&config, process_signal_efd) {
        Ok(daemon) => daemon,
        Err(e) => {
            log_error!("{e}");
            return exit_code(&e);
        }
    };
    if let Err(e) = process_signal::install_signals(&[SIGTERM, SIGINT]) {
        log_error!("Failed to install the signal handlers: {e}");
        daemon.shutdown(true);
        return ExitCode::FAILURE;
    }

    sd_notify::notify(sd_notify::State::Ready);
    let stop = run(&mut daemon, config_path.as_deref());
    let code = match &stop {
        Ok(Stop::Signal(signum)) => {
            log_info!("Received {}, shutting down", process_signal::signal_name(*signum));
            ExitCode::SUCCESS
        }
        Ok(Stop::Internal) => ExitCode::from(EXIT_SOFTWARE),
        Ok(Stop::Reload) => {
            log_info!("Reloading the config: restarting");
            ExitCode::SUCCESS
        }
        Err(e) => {
            log_error!("{e}, shutting down");
            exit_code(e)
        }
    };
    let reload = matches!(stop, Ok(Stop::Reload));
    let runtime_lock = daemon.shutdown(!reload);
    if reload {
        // from here a stop ends the process at once (shutdown is done, the history synced), so
        // the exec below can't swallow one
        let _ = process_signal::default_action(SIGTERM);
        let _ = process_signal::default_action(SIGINT);
        // a stop that came during the shutdown wins over the reload
        if let Some(signum) = process_signal::stop_reason().filter(|s| *s > 0) {
            log_info!("Received {} while reloading, shutting down", process_signal::signal_name(signum));
            sd_notify::notify(sd_notify::State::Stopping);
            return ExitCode::SUCCESS;
        }
        return reexec();
    }
    drop(runtime_lock);
    code
}

enum ArgsExit {
    Help,
    Version,
    Usage(String),
}

/// `--config <path>`.
fn config_path_arg() -> Result<Option<PathBuf>, ArgsExit> {
    let mut args = env::args_os().skip(1);
    let mut path = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--config") => match args.next() {
                Some(p) => path = Some(PathBuf::from(p)),
                None => return Err(ArgsExit::Usage("--config needs a path".into())),
            },
            Some("-h" | "--help") => return Err(ArgsExit::Help),
            Some("-V" | "--version") => return Err(ArgsExit::Version),
            _ => return Err(ArgsExit::Usage(format!("unknown argument {}", arg.display()))),
        }
    }
    Ok(path)
}

// the same binary and arguments in this process: the PID stays, so systemd and exec-once keep it.
// every fd is close-on-exec, so the locks are free again for the new run.
fn reexec() -> ExitCode {
    let mut args: Vec<_> = env::args_os().collect();
    let argv0 = (!args.is_empty()).then(|| args.remove(0));
    // after a package upgrade /proc/self/exe names the deleted binary: argv[0] finds the new one
    let programs: Vec<_> = env::current_exe().ok().map(|p| p.into_os_string()).into_iter().chain(argv0).collect();
    // a SIGHUP before the new run installs its handlers would end it
    if let Err(e) = process_signal::ignore(SIGHUP) {
        log_warn!("Failed to ignore SIGHUP for the restart: {e}");
    }
    for (i, program) in programs.iter().enumerate() {
        let e = Command::new(program).args(&args).exec();
        if i + 1 < programs.len() {
            log_debug!("Failed to restart {}: {e}, trying the next path", program.display());
        } else {
            log_error!("Failed to restart {} for the reload: {e}", program.display());
        }
    }
    ExitCode::FAILURE
}

fn exit_code(e: &io::Error) -> ExitCode {
    match e.kind() {
        ErrorKind::Unsupported | ErrorKind::ResourceBusy => ExitCode::from(EXIT_UNAVAILABLE),
        _ => ExitCode::FAILURE,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn init_wal(store: &FsDataStore, seq_counter: &mut u64) -> io::Result<(Sender<LogMsg>, Receiver<()>, Restored)> {
    log_debug!("Opening WAL file and restoring..");
    let (log, restored) = WriteAheadLog::open_restore(store.wal_dir(), store.payloads_dir())?;
    *seq_counter = restored.next_seq;
    log_debug!("Spawning WAL..");
    let (log_tx, wal_done) = log.start()?;
    Ok((log_tx, wal_done, restored))
}

fn run(daemon: &mut Daemon, config_path: Option<&Path>) -> io::Result<Stop> {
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
        let deadline = [daemon.paste.next_deadline(), daemon.reload_at].into_iter().flatten().min();
        let timeout = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        let (wl_events, job_events, ipc_events, process_signal_events, input_events) = {
            // Without an input connection the last entry is a placeholder that is not polled.
            let input_fd = daemon.paste.as_fd();
            let mut fds = [
                PollFd::new(daemon.session.as_fd(), events),
                PollFd::new(daemon.jobs.as_fd(), PollEvents::IN),
                PollFd::new(daemon.ipc_requests.as_fd(), PollEvents::IN),
                PollFd::new(daemon.process_signal_efd.as_fd(), PollEvents::IN),
                PollFd::new(input_fd.unwrap_or(daemon.jobs.as_fd()), input_events),
            ];
            let polled = if input_fd.is_some() { fds.len() } else { fds.len() - 1 };
            poll(&mut fds[..polled], timeout)?;
            (fds[0].revents(), fds[1].revents(), fds[2].revents(), fds[3].revents(), fds[4].revents())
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
        if process_signal_events.has_any(PollEvents::IN) {
            daemon.process_signal_efd.drain()?;
            match process_signal::stop_reason() {
                Some(signum) if signum > 0 => return Ok(Stop::Signal(signum)),
                Some(_) => return Ok(Stop::Internal),
                None => {}
            }
            if process_signal::reset_reload() {
                if daemon.reload_at.is_none() {
                    log_info!("Received SIGHUP, reloading the config in {RELOAD_DEBOUNCE:?}");
                }
                daemon.reload_at = Some(Instant::now() + RELOAD_DEBOUNCE);
            }
        }
        if daemon.reload_at.is_some_and(|at| Instant::now() >= at) {
            daemon.reload_at = None;
            // a broken file must not take the running daemon down
            match config::load(config_path) {
                Ok(_) => return Ok(Stop::Reload),
                Err(e) => log_error!("{e}\nKeeping the running config"),
            }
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
                WlSessionEvent::PrimarySelection { .. } if daemon.track_primary => {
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
