use std::time::Duration;

use crate::ffi::definitions::{CLOCK_MONOTONIC, CLOCK_THREAD_CPUTIME_ID, clock_gettime, timespec};

// "Instant" reads the same clock but hides its value, and Wayland input timestamps need it.
pub fn monotonic_now() -> Duration {
    clock_now(CLOCK_MONOTONIC)
}

pub fn thread_cpu_time() -> Duration {
    clock_now(CLOCK_THREAD_CPUTIME_ID)
}

fn clock_now(clock: i32) -> Duration {
    let mut timespec = timespec { tv_sec: 0, tv_nsec: 0 };

    // SAFETY: clock is one of the clock ids above, valid on every Linux arch, and timespec is a valid pointer we own.
    let res = unsafe { clock_gettime(clock, &mut timespec as *mut timespec) };

    if res < 0 {
        return Duration::ZERO;
    }

    Duration::from_secs(timespec.tv_sec as u64).saturating_add(Duration::from_nanos(timespec.tv_nsec as u64))
}
