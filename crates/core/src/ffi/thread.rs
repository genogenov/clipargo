use std::io;

use crate::ffi::definitions::{PRIO_PROCESS, getpriority, setpriority};
pub use crate::ffi::time::thread_cpu_time;

pub fn lower_current_thread_priority(by: u8) -> io::Result<i32> {
    // SAFETY: integer arguments only. PRIO_PROCESS with who 0 is the calling thread, which always exists.
    let now = unsafe { getpriority(PRIO_PROCESS, 0) };
    let target = (now + i32::from(by)).min(19);
    // SAFETY: integer arguments only; raising the nice value needs no privilege.
    if unsafe { setpriority(PRIO_PROCESS, 0, target) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(target)
}
