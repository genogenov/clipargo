use std::{
    ffi::CStr,
    fs::File,
    io,
    os::fd::{AsRawFd, BorrowedFd, FromRawFd},
};

use crate::ffi::definitions::{F_GETFL, F_SETFL, F_SETPIPE_SZ, MFD_CLOEXEC, O_NONBLOCK, fcntl, memfd_create};

pub fn resize_pipe(fd: BorrowedFd, size: i32) -> io::Result<usize> {
    // SAFETY: F_SETPIPE_SZ is a valid fcntl command for setting the pipe size, which takes one arg.
    let res = unsafe { fcntl(fd.as_raw_fd(), F_SETPIPE_SZ, size) };

    if res > -1 {
        return Ok(res as usize);
    }

    Err(io::Error::last_os_error())
}

/// An anonymous in-memory file. Without MFD_NOEXEC_SEAL, which kernels before 6.3 reject; with vm.memfd_noexec set, kernels from 6.6 (and fixed 6.3-6.5) seal it anyway.
pub fn memfd(name: &CStr) -> io::Result<File> {
    // SAFETY: name is a NUL-terminated string that outlives the call.
    let fd = unsafe { memfd_create(name.as_ptr(), MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: memfd_create just returned this fd and nothing else owns it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Sets or clears O_NONBLOCK on the open file description behind `fd` (shared with its dups).
pub fn set_nonblocking(fd: BorrowedFd, nonblock: bool) -> io::Result<()> {
    let raw = fd.as_raw_fd();
    // SAFETY: F_GETFL takes no argument and is a valid fcntl
    let flags = unsafe { fcntl(raw, F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }

    if has_nonblock(flags) != nonblock {
        // SAFETY: flags come from F_GETFL; only O_NONBLOCK is modified.
        let fcntl_result = unsafe { fcntl(raw, F_SETFL, set_nonblock(flags, nonblock)) };
        if fcntl_result == -1 {
            return Err(io::Error::last_os_error());
        }
    }

    Ok(())
}

fn set_nonblock(flags: i32, nonblock: bool) -> i32 {
    if nonblock { flags | O_NONBLOCK } else { flags & !O_NONBLOCK }
}

fn has_nonblock(flags: i32) -> bool {
    flags & O_NONBLOCK != 0
}
