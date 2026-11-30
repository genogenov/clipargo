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
    definitions::{__errno_location, SIG_ERR, signal, write},
    event_fd::EventFd,
};

pub const STOP_INTERNAL: i32 = -1;

static EXIT_SIGNAL: OnceLock<EventFd> = OnceLock::new();
static EXIT_SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);
static EXIT_REASON: AtomicI32 = AtomicI32::new(0);
static RELOAD_REQUESTED: AtomicBool = AtomicBool::new(false);

/// SIGHUP asks for a reload, every other signal in `signals` for a stop. The returned eventfd
/// becomes readable after each: poll it, `drain` it, then check `stop_reason` and `take_reload`.
pub fn install_signals(signals: &[i32]) -> io::Result<&'static EventFd> {
    let exit_signal = match EXIT_SIGNAL.get() {
        Some(exit_signal) => exit_signal,
        None => {
            let exit_signal = EventFd::new()?;
            EXIT_SIGNAL.get_or_init(|| exit_signal)
        }
    };
    EXIT_SIGNAL_FD.store(exit_signal.as_fd().as_raw_fd(), Ordering::Release);
    for &signum in signals {
        // SAFETY: on_signal does only async-signal-safe work; signal() keeps it installed with SA_RESTART on glibc and musl.
        if unsafe { signal(signum, on_signal as extern "C" fn(i32) as usize) } == SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(exit_signal)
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

extern "C" fn on_signal(signum: i32) {
    if signum == SIGHUP {
        RELOAD_REQUESTED.store(true, Ordering::Release);
    } else {
        let _ = EXIT_REASON.compare_exchange(0, signum, Ordering::AcqRel, Ordering::Acquire);
    }
    let one = 1u64.to_ne_bytes();
    // SAFETY: async-signal-safe only (signal-safety(7)): lock-free atomics and write(2) on an fd that is
    // never closed; errno is restored, so the code the signal interrupted still sees its own.
    unsafe {
        let errno = __errno_location();
        let saved = *errno;
        write(EXIT_SIGNAL_FD.load(Ordering::Acquire), one.as_ptr(), one.len());
        *errno = saved;
    }
}
