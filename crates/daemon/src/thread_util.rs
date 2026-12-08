use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, JoinHandle},
};

use clipargo_core::{
    ffi::process_signal::{self, STOP_INTERNAL},
    log_error,
};

/// A thread the daemon can't run without such as the index, the WAL and the IPC listener. If it ends
/// while nothing asked for a stop (a panic or a bug), the daemon shuts down.
pub fn spawn_critical_thread<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> io::Result<JoinHandle<T>> {
    thread::Builder::new().name(name.to_owned()).spawn(move || {
        let _guard = EndGuard;
        f()
    })
}

static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

pub fn mark_shutting_down() {
    SHUTTING_DOWN.store(true, Ordering::Release);
}

// runs on a return and while unwinding
struct EndGuard;

impl Drop for EndGuard {
    fn drop(&mut self) {
        if !SHUTTING_DOWN.load(Ordering::Acquire) && process_signal::stop_reason().is_none() {
            log_error!(
                "Critical thread '{}' ended, shutting down",
                thread::current().name().unwrap_or("<unnamed>")
            );
            process_signal::request_stop(STOP_INTERNAL);
        }
    }
}
