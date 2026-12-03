use std::{
    io,
    os::fd::{AsFd, AsRawFd},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
};

pub use crate::ffi::definitions::{SIGHUP, SIGINT, SIGTERM};
use crate::ffi::{
    definitions::{__errno_location, SIG_DFL, SIG_ERR, SIG_IGN, signal, write},
    event_fd::EventFd,
};

pub const STOP_INTERNAL: i32 = -1;

static EXIT_SIGNAL: OnceLock<EventFd> = OnceLock::new();
static EXIT_SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);
static EXIT_REASON: AtomicI32 = AtomicI32::new(0);
static RELOAD_REQUESTED: AtomicBool = AtomicBool::new(false);

/// SIGHUP asks for a reload, every other signal for a stop. Returns the eventfd that fires.
pub fn install_signals(signals: &[i32]) -> io::Result<&'static EventFd> {
    let fd = init_signal_fd()?;
    for &signum in signals {
        // SAFETY: on_signal does only async-signal-safe work
        if unsafe { signal(signum, on_signal as extern "C" fn(i32) as usize) } == SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(fd)
}

pub fn ignore(signum: i32) -> io::Result<()> {
    // SAFETY: SIG_IGN installs no code of ours
    if unsafe { signal(signum, SIG_IGN) } == SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Back to the kernel's default action for `signum`.
pub fn default_action(signum: i32) -> io::Result<()> {
    // SAFETY: SIG_DFL installs no code of ours
    if unsafe { signal(signum, SIG_DFL) } == SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn request_stop(reason: i32) {
    let _ = EXIT_REASON.compare_exchange(0, reason, Ordering::AcqRel, Ordering::Acquire);
    if let Some(signal) = EXIT_SIGNAL.get() {
        let _ = signal.signal();
    }
}

pub fn stop_reason() -> Option<i32> {
    match EXIT_REASON.load(Ordering::Acquire) {
        0 => None,
        reason => Some(reason),
    }
}

pub fn reset_reload() -> bool {
    RELOAD_REQUESTED.swap(false, Ordering::AcqRel)
}

pub fn signal_name(signum: i32) -> &'static str {
    match signum {
        SIGHUP => "SIGHUP",
        SIGINT => "SIGINT",
        SIGTERM => "SIGTERM",
        _ => "a signal",
    }
}

fn init_signal_fd() -> io::Result<&'static EventFd> {
    if let Some(fd) = EXIT_SIGNAL.get() {
        return Ok(fd);
    }
    let new = EventFd::new()?;
    Ok(EXIT_SIGNAL.get_or_init(|| {
        EXIT_SIGNAL_FD.store(new.as_fd().as_raw_fd(), Ordering::Release);
        new
    }))
}

extern "C" fn on_signal(signum: i32) {
    if signum == SIGHUP {
        RELOAD_REQUESTED.store(true, Ordering::Release);
    } else {
        let _ = EXIT_REASON.compare_exchange(0, signum, Ordering::AcqRel, Ordering::Acquire);
    }
    let one = 1u64.to_ne_bytes();
    // SAFETY: async-signal-safe only
    unsafe {
        let errno = __errno_location();
        let saved = *errno;
        write(EXIT_SIGNAL_FD.load(Ordering::Acquire), one.as_ptr().cast(), one.len());
        *errno = saved;
    }
}
