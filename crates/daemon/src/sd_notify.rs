use std::{
    env,
    ffi::OsStr,
    io,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            ffi::OsStrExt,
            net::{SocketAddr, UnixDatagram},
        },
    },
};

use clipleaf_core::log_warn;

/// systemd's readiness protocol (sd_notify(3)) - https://man.archlinux.org/man/sd_notify.3.en <br>
/// one datagram to $NOTIFY_SOCKET, a path or an
/// abstract name ("@...").
/// Without the variable (not started by systemd) it does nothing.
pub fn notify(state: State) {
    let Some(socket) = env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    if let Err(e) = send(&socket, state.as_str()) {
        log_warn!("Failed to tell systemd {}: {e}", state.as_str());
    }
}

/// What clipleafd reports to systemd.
#[derive(Clone, Copy, Debug)]
pub enum State {
    Ready,
    Stopping,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Ready => "READY=1",
            State::Stopping => "STOPPING=1",
        }
    }
}

fn send(socket: &OsStr, state: &str) -> io::Result<()> {
    let addr = match socket.as_bytes() {
        [b'@', name @ ..] => SocketAddr::from_abstract_name(name)?,
        [b'/', ..] => SocketAddr::from_pathname(socket)?,
        _ => return Err(io::Error::other("NOTIFY_SOCKET is neither a path nor an abstract name")),
    };
    UnixDatagram::unbound()?.send_to_addr(state.as_bytes(), &addr)?;
    Ok(())
}
