//! `clipleafd`'s life cycle through the real binary: how it stops on a signal (exit status, the
//! socket, what is left on disk), what it tells systemd, the open-file limit it raises, the exit
//! statuses of a refused start, the config file (lookup order, validation, settings applied) and a
//! reload on SIGHUP (it restarts in place into the new config, same pid).
//!
//! A refused start never reaches the compositor: `run_to_exit` runs it with no compositor at all,
//! so a daemon that got past its config exits with 1 (cannot connect) instead.

mod common;

use std::{
    fs,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixDatagram},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use clipleaf_core::ffi::process_signal::{SIGHUP, SIGINT, SIGTERM};
use clipleaf_ipc::{
    client::Client,
    protocol::v1::models::{Clear, EntrySummary, List, ListReply},
};
use common::{ipc::*, *};

const EXIT_OK: i32 = 0;
const EXIT_NO_COMPOSITOR: i32 = 1;
const EXIT_USAGE: i32 = 64;
const EXIT_UNAVAILABLE: i32 = 69;
const EXIT_CONFIG: i32 = 78;
/// The reload debounce is 1.5 s after the last SIGHUP: a reload is seen well within this.
const RELOAD_SEEN: Duration = Duration::from_secs(5);
/// Long enough past the debounce that a reload that was going to happen would have.
const NO_RELOAD: Duration = Duration::from_millis(3000);

fn client(daemon: &mut Daemon) -> Client {
    drop(connect(daemon)); // waits until the daemon listens
    Client::connect_handshake(daemon.socket(), 4096, 64 * 1024, Some(GUARD)).expect("handshake")
}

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

fn texts(entries: &[EntrySummary]) -> Vec<String> {
    entries
        .iter()
        .map(|e| String::from_utf8_lossy(&e.types[0].preview).into_owned())
        .collect()
}

/// A config file in a dir of its own, removed with the state dir's.
fn config_file(state: &StateDir, name: &str, text: &str) -> PathBuf {
    let path = state.root().join("config").join(name).join("clipleaf/config.toml");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

/// The `<dir>` a config file at `<dir>/clipleaf/config.toml` is looked up in.
fn config_dir(file: &Path) -> &Path {
    file.parent().unwrap().parent().unwrap()
}

fn code(status: std::process::ExitStatus) -> Option<i32> {
    status.code()
}

/// A SIGHUP during the startup is a reload for later, not the signal's default action: it doesn't
/// end the daemon.
#[test]
fn a_sighup_while_the_compositor_never_answers_does_not_end_it() {
    use clipleaf_core::ffi::poll::{PollEvents, PollFd, PollResult, poll};
    use clipleaf_test_common::raw::RawCompositor;

    let state = StateDir::new();
    let runtime = RuntimeDir::new();
    let comp = RawCompositor::new();
    let mut command = Launch::default().command(&state, &runtime, comp.path().as_os_str());
    let child = command.env("CLIPLEAF_LOG", "off").stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut child = clipleaf_test_common::bins::Guarded::new(child);
    let mut listener = [PollFd::new(comp.listener_fd(), PollEvents::IN)];
    assert!(matches!(poll(&mut listener, Some(WAIT)), Ok(PollResult::Ready(_))), "never connected");
    let peer = comp.accept(); // and never answer its registry request
    let mut fds = [PollFd::new(peer.as_fd(), PollEvents::IN)];
    assert!(matches!(poll(&mut fds, Some(WAIT)), Ok(PollResult::Ready(_))), "never asked");

    send_signal(child.child().id(), SIGHUP);
    std::thread::sleep(Duration::from_millis(200));
    assert!(child.child().try_wait().unwrap().is_none(), "a SIGHUP ended it");
}

/// Whether `needle` occurs anywhere in the log or the payload files.
fn on_disk(state: &StateDir, needle: &[u8]) -> bool {
    let contains = |bytes: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    contains(&state.wal_bytes())
        || fs::read_dir(state.payloads())
            .unwrap()
            .any(|e| contains(&fs::read(e.unwrap().path()).unwrap()))
}

// ---- stopping ----

#[test]
fn sigterm_and_sigint_end_it_with_status_0_and_remove_the_socket() {
    for signal in [SIGTERM, SIGINT] {
        let mut daemon = Daemon::start();
        drop(client(&mut daemon));
        assert!(daemon.socket().exists());

        daemon.signal(signal);
        let status = daemon.wait_exit();
        assert_eq!(code(status), Some(EXIT_OK), "signal {signal}: {status}");
        assert!(!daemon.socket().exists(), "signal {signal}: the socket is left behind");
    }
}

#[test]
fn text_cleared_right_before_a_sigterm_is_gone_from_the_log_and_the_payload_files() {
    let state = StateDir::new();
    let mut daemon = Daemon::start_in(&state);
    let small = b"secret-inline-7a".to_vec();
    let mut big = b"secret-payload-7a".to_vec();
    big.resize(64 * 1024, b'x');
    daemon.copy_new(&[(UTF8, &small)]);
    daemon.copy_new(&[(UTF8, &big)]);
    assert!(on_disk(&state, &small) && on_disk(&state, b"secret-payload-7a"));

    let mut c = client(&mut daemon);
    let cleared: clipleaf_ipc::protocol::v1::models::ClearReply = c.call(&Clear { include_pinned: false }).expect("Clear");
    assert_eq!(cleared.removed, 2);
    daemon.signal(SIGTERM);
    assert_eq!(code(daemon.wait_exit()), Some(EXIT_OK));

    assert!(!on_disk(&state, &small), "the inline text is still in the log");
    assert!(!on_disk(&state, b"secret-payload-7a"), "the large text is still on disk");
}

#[test]
fn a_sigterm_while_the_compositor_never_answers_ends_it_at_once() {
    use clipleaf_core::ffi::poll::{PollEvents, PollFd, PollResult, poll};
    use clipleaf_test_common::raw::RawCompositor;
    use std::os::unix::process::ExitStatusExt;

    let state = StateDir::new();
    let runtime = RuntimeDir::new();
    let comp = RawCompositor::new();
    let mut command = Launch::default().command(&state, &runtime, comp.path().as_os_str());
    let child = command.env("CLIPLEAF_LOG", "off").stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut child = clipleaf_test_common::bins::Guarded::new(child);
    let mut listener = [PollFd::new(comp.listener_fd(), PollEvents::IN)];
    assert!(matches!(poll(&mut listener, Some(WAIT)), Ok(PollResult::Ready(_))), "never connected");
    let peer = comp.accept(); // and never answer its registry request
    let mut fds = [PollFd::new(peer.as_fd(), PollEvents::IN)];
    assert!(matches!(poll(&mut fds, Some(WAIT)), Ok(PollResult::Ready(_))), "never asked");

    send_signal(child.child().id(), SIGTERM);
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.child().try_wait().unwrap() {
            break status;
        }
        assert!(start.elapsed() < Duration::from_secs(2), "still running after the SIGTERM");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(status.signal(), Some(SIGTERM), "{status}");
}

// ---- systemd ----

/// Every datagram the daemon sends to `socket` until it exits, in order.
fn notifications(socket: &UnixDatagram, daemon: &mut Daemon) -> Vec<String> {
    socket.set_read_timeout(Some(WAIT)).unwrap();
    let mut buf = [0u8; 256];
    let n = socket.recv(&mut buf).expect("READY=1");
    let ready = String::from_utf8_lossy(&buf[..n]).into_owned();
    daemon.signal(SIGTERM);
    assert_eq!(code(daemon.wait_exit()), Some(EXIT_OK));
    socket.set_nonblocking(true).unwrap();
    let mut got = vec![ready];
    while let Ok(n) = socket.recv(&mut buf) {
        got.push(String::from_utf8_lossy(&buf[..n]).into_owned());
    }
    got
}

#[test]
fn it_tells_systemd_ready_once_started_and_stopping_on_sigterm_on_a_path_socket() {
    let state = StateDir::new();
    let runtime = RuntimeDir::new();
    let path = state.root().join("notify.sock");
    let socket = UnixDatagram::bind(&path).unwrap();
    let mut daemon = Daemon::start_launch(&state, &runtime, &Launch::default().env("NOTIFY_SOCKET", &path));

    assert_eq!(notifications(&socket, &mut daemon), ["READY=1", "STOPPING=1"]);
}

#[test]
fn it_tells_systemd_on_an_abstract_socket_too() {
    let state = StateDir::new();
    let runtime = RuntimeDir::new();
    let name = format!("clipleafd-test-notify-{}", std::process::id());
    let socket = UnixDatagram::bind_addr(&SocketAddr::from_abstract_name(&name).unwrap()).unwrap();
    let mut daemon = Daemon::start_launch(&state, &runtime, &Launch::default().env("NOTIFY_SOCKET", format!("@{name}")));

    assert_eq!(notifications(&socket, &mut daemon), ["READY=1", "STOPPING=1"]);
}

// ---- open-file limit ----

/// `(soft, hard)` "Max open files" of a running process.
fn nofile(pid: u32) -> (String, String) {
    let limits = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let line = limits.lines().find(|l| l.starts_with("Max open files")).unwrap();
    let mut fields = line["Max open files".len()..].split_whitespace();
    (fields.next().unwrap().to_owned(), fields.next().unwrap().to_owned())
}

#[test]
fn it_raises_its_soft_open_file_limit_to_the_hard_limit() {
    let state = StateDir::new();
    let runtime = RuntimeDir::new();
    let launch = Launch {
        soft_nofile: Some(256),
        ..Launch::default()
    };
    let mut daemon = Daemon::start_launch(&state, &runtime, &launch);

    let (soft, hard) = nofile(daemon.pid());
    assert_eq!(soft, hard);
}

// ---- refused starts ----

#[test]
fn a_second_daemon_on_the_same_history_or_the_same_runtime_dir_exits_with_69() {
    let state = StateDir::new();
    let runtime = RuntimeDir::new();
    let _first = Daemon::start_with(&state, &runtime);

    let (status, stderr) = run_to_exit(&state, &RuntimeDir::new(), &Launch::default());
    assert_eq!(code(status), Some(EXIT_UNAVAILABLE), "same history: {stderr}");
    let (status, stderr) = run_to_exit(&StateDir::new(), &runtime, &Launch::default());
    assert_eq!(code(status), Some(EXIT_UNAVAILABLE), "same runtime dir: {stderr}");
}

#[test]
fn bad_arguments_exit_with_64() {
    let state = StateDir::new();
    for args in [&["--bogus"][..], &["--config"], &["extra"]] {
        let launch = Launch {
            args: args.iter().map(Into::into).collect(),
            ..Launch::default()
        };
        let (status, stderr) = run_to_exit(&state, &RuntimeDir::new(), &launch);
        assert_eq!(code(status), Some(EXIT_USAGE), "{args:?}: {stderr}");
    }
}

// ---- config ----

#[test]
fn an_invalid_config_exits_with_78_and_names_the_line() {
    let state = StateDir::new();
    let cases = [
        ("[history]\nlimit = 0\n", "limit = 0"),
        ("[history]\nlimt = 5\n", "limt"),
        ("[paste]\nunknown_app = \"alt+v\"\n", "alt+v"),
        ("[storage]\ninline_max_bytes = 9000\n", "inline_max_bytes"),
        ("[storage]\ninline_max_bytes = 512\n", "inline_max_bytes"),
        ("[history\n", "history"),
    ];
    for (i, (text, named)) in cases.iter().enumerate() {
        let file = config_file(&state, &format!("bad{i}"), text);
        let (status, stderr) = run_to_exit(&state, &RuntimeDir::new(), &Launch::config(&file));
        assert_eq!(code(status), Some(EXIT_CONFIG), "{text:?}: {stderr}");
        assert!(stderr.contains(named), "{text:?}: the error doesn't show {named:?}: {stderr}");
    }
}

#[test]
fn a_config_path_that_does_not_exist_exits_with_78() {
    let state = StateDir::new();
    let missing = state.root().join("no-such-config.toml");
    let (status, stderr) = run_to_exit(&state, &RuntimeDir::new(), &Launch::config(&missing));
    assert_eq!(code(status), Some(EXIT_CONFIG), "{stderr}");
}

#[test]
fn the_first_config_file_found_is_used_and_the_others_are_never_read() {
    let state = StateDir::new();
    let valid = config_file(&state, "valid", "[history]\nlimit = 5\n");
    let invalid = config_file(&state, "invalid", "[history]\nlimit = 0\n");
    let home = state.root().join("home");
    let home_config = home.join(".config/clipleaf/config.toml");
    let run = |launch: Launch| code(run_to_exit(&state, &RuntimeDir::new(), &launch).0);

    // --config wins over everything
    let launch = Launch::config(&valid).env("XDG_CONFIG_HOME", config_dir(&invalid));
    assert_eq!(run(launch), Some(EXIT_NO_COMPOSITOR), "--config");
    // $XDG_CONFIG_HOME is read, and wins over $XDG_CONFIG_DIRS
    assert_eq!(run(Launch::default().env("XDG_CONFIG_HOME", config_dir(&invalid))), Some(EXIT_CONFIG));
    let launch = Launch::default()
        .env("XDG_CONFIG_HOME", config_dir(&valid))
        .env("XDG_CONFIG_DIRS", config_dir(&invalid));
    assert_eq!(run(launch), Some(EXIT_NO_COMPOSITOR), "XDG_CONFIG_HOME over XDG_CONFIG_DIRS");
    // ~/.config is read when $XDG_CONFIG_HOME has no file, before $XDG_CONFIG_DIRS
    fs::create_dir_all(home_config.parent().unwrap()).unwrap();
    fs::write(&home_config, "[history]\nlimit = 0\n").unwrap();
    let empty = state.root().join("empty");
    let launch = Launch::default()
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &empty)
        .env("XDG_CONFIG_DIRS", config_dir(&valid));
    assert_eq!(run(launch), Some(EXIT_CONFIG), "~/.config before XDG_CONFIG_DIRS");
    // $XDG_CONFIG_DIRS is read last, in order
    let launch = Launch::default().env(
        "XDG_CONFIG_DIRS",
        format!("{}:{}", config_dir(&invalid).display(), config_dir(&valid).display()),
    );
    assert_eq!(run(launch), Some(EXIT_CONFIG), "XDG_CONFIG_DIRS in order");
}

#[test]
fn the_history_limit_from_the_config_evicts_the_oldest_entry() {
    let state = StateDir::new();
    let file = config_file(&state, "limit", "[history]\nlimit = 2\n");
    let mut daemon = Daemon::start_launched_in(&state, &Launch::config(&file));
    let first = daemon.copy_new(&[(UTF8, b"one")]).id;
    daemon.copy_new(&[(UTF8, b"two")]);
    daemon.copy_new(&[(UTF8, b"three")]);

    assert_eq!(daemon.next_delete(), first);
    assert_eq!(texts(&list_all(&mut client(&mut daemon))), ["three", "two"]);
}

#[test]
fn a_lower_limit_at_startup_evicts_the_oldest_entries_at_once() {
    let state = StateDir::new();
    let mut daemon = Daemon::start_in(&state);
    for text in [b"one", b"two", b"six"] {
        daemon.copy_new(&[(UTF8, text)]);
    }
    daemon.stop();

    let file = config_file(&state, "limit", "[history]\nlimit = 1\n");
    let mut daemon = Daemon::start_launched_in(&state, &Launch::config(&file));
    assert_eq!(texts(&list_all(&mut client(&mut daemon))), ["six"]);
}

// ---- reload ----

/// A daemon on `file`, with its input connection accepted: a reload's reconnect is then the next
/// connection the compositor sees.
fn start_reloadable(state: &StateDir, file: &Path) -> (Daemon, impl Sized) {
    let daemon = Daemon::start_launched_in(state, &Launch::config(file));
    let input = daemon.accept_input();
    (daemon, input)
}

#[test]
fn sighup_restarts_it_in_place_into_the_new_config_and_keeps_the_history() {
    let state = StateDir::new();
    let file = config_file(&state, "reload", "[history]\nlimit = 10\n");
    let (mut daemon, _input) = start_reloadable(&state, &file);
    for text in [b"one", b"two", b"six"] {
        daemon.copy_new(&[(UTF8, text)]);
    }
    let pid = daemon.pid();

    fs::write(&file, "[history]\nlimit = 2\n").unwrap();
    daemon.signal(SIGHUP);
    assert!(daemon.reconnects_within(RELOAD_SEEN), "no restart after SIGHUP");
    assert_eq!(daemon.pid(), pid, "a reload keeps the pid");
    assert_eq!(texts(&list_all(&mut client(&mut daemon))), ["six", "two"], "the new limit applies");

    daemon.signal(SIGTERM);
    assert_eq!(code(daemon.wait_exit()), Some(EXIT_OK));
}

#[test]
fn sighup_with_an_invalid_config_keeps_it_running_on_the_old_one() {
    let state = StateDir::new();
    let file = config_file(&state, "reload", "[history]\nlimit = 10\n");
    let (mut daemon, _input) = start_reloadable(&state, &file);
    daemon.copy_new(&[(UTF8, b"kept")]);

    fs::write(&file, "[history]\nlimit = 0\n").unwrap();
    daemon.signal(SIGHUP);
    assert!(!daemon.reconnects_within(NO_RELOAD), "it restarted into an invalid config");
    assert!(daemon.exited().is_none());
    assert_eq!(texts(&list_all(&mut client(&mut daemon))), ["kept"]);
}

#[test]
fn a_burst_of_sighups_gives_one_reload() {
    let state = StateDir::new();
    let file = config_file(&state, "reload", "[history]\nlimit = 10\n");
    let (mut daemon, _input) = start_reloadable(&state, &file);

    for _ in 0..3 {
        daemon.signal(SIGHUP);
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(daemon.reconnects_within(RELOAD_SEEN), "no restart after the SIGHUPs");
    let _input = daemon.accept_input();
    assert!(!daemon.reconnects_within(NO_RELOAD), "a second restart");
}

#[test]
fn a_sigterm_while_a_reload_waits_stops_it_without_the_reload() {
    let state = StateDir::new();
    let file = config_file(&state, "reload", "[history]\nlimit = 10\n");
    let (mut daemon, _input) = start_reloadable(&state, &file);

    daemon.signal(SIGHUP);
    // well inside the 1.5 s debounce, long after the main loop has scheduled the reload
    std::thread::sleep(Duration::from_millis(300));
    daemon.signal(SIGTERM);
    // exit 0 from the old image is the proof: a reload would have exec'd, not exited
    assert_eq!(code(daemon.wait_exit()), Some(EXIT_OK));
}

#[test]
fn a_sigterm_during_the_reloads_shutdown_stops_it_without_the_restart() {
    let state = StateDir::new();
    let file = config_file(&state, "reload", "[history]\nlimit = 10\n");
    let (mut daemon, _input) = start_reloadable(&state, &file);
    drop(client(&mut daemon));

    daemon.signal(SIGHUP);
    // the shutdown stops IPC first: once the socket is gone, the reload's shutdown is running
    let start = std::time::Instant::now();
    while daemon.socket().exists() {
        assert!(start.elapsed() < RELOAD_SEEN, "the reload never started");
        std::thread::sleep(Duration::from_millis(1));
    }
    daemon.signal(SIGTERM);
    // the stop wins: exit 0 when the shutdown sees it, or the SIGTERM's default action when it lands
    // after the exec, before the new run's handlers - either way the daemon is gone for good
    let status = daemon.wait_exit();
    use std::os::unix::process::ExitStatusExt;
    assert!(code(status) == Some(EXIT_OK) || status.signal() == Some(SIGTERM), "{status}");
}

/// The sample config in docs/CONFIGURATION.md starts the daemon as it is.
#[test]
fn the_documented_sample_config_is_valid() {
    let docs = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/CONFIGURATION.md")).unwrap();
    let sample = docs
        .split("```toml\n")
        .skip(1)
        .filter_map(|block| block.split_once("```").map(|(toml, _)| toml))
        .find(|toml| toml.contains("[history]"))
        .expect("a toml block with [history] in docs/CONFIGURATION.md");
    let state = StateDir::new();
    let file = config_file(&state, "readme", sample);
    let (status, stderr) = run_to_exit(&state, &RuntimeDir::new(), &Launch::config(&file));
    assert_eq!(code(status), Some(EXIT_NO_COMPOSITOR), "{stderr}");
}

/// Under systemd every line of a message is a journal record: each carries the priority, so
/// `journalctl -p err` shows all of a config error, not just its first line.
#[test]
fn every_line_of_an_error_carries_its_journal_priority() {
    use std::os::unix::fs::MetadataExt;
    let state = StateDir::new();
    let file = config_file(&state, "bad", "[history]\nlimit = 0\n");
    let log_path = state.root().join("stderr.log");
    let log = fs::File::create(&log_path).unwrap();
    let meta = log.metadata().unwrap();
    let launch = Launch::config(&file).env("JOURNAL_STREAM", format!("{}:{}", meta.dev(), meta.ino()));
    let runtime = RuntimeDir::new();
    let mut command = launch.command(&state, &runtime, std::ffi::OsStr::new("clipleaf-test-no-compositor"));
    let status = command.env("CLIPLEAF_LOG", "info").stderr(log).status().unwrap();
    assert_eq!(code(status), Some(EXIT_CONFIG));

    let text = fs::read_to_string(&log_path).unwrap();
    assert!(text.lines().count() > 1, "a one-line error proves nothing: {text}");
    for line in text.lines() {
        assert!(line.starts_with("<3>"), "{line:?} in:\n{text}");
    }
}
