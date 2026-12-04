use std::{
    io::{self, ErrorKind},
    os::fd::AsFd,
    time::Instant,
};

use crate::{
    WlBufferedStream, WlDisplay, WlMessageRouter,
    unix_fd_stream::ReadMode,
    wl::{pointer_session::pointer_state::PointerState, wl_message_router::Route},
};

// The output the pointer is on, with the pointer in that output's logical coordinates. When no pointer enter comes
// in time: the output the compositor picks for a surface created without one, if it told, and no pointer.
#[derive(Debug)]
pub struct WlPointerPlacement {
    pub output: Option<Box<str>>,
    pub pointer: Option<(f64, f64)>,
}

pub struct WlPointerSession {
    stream: WlBufferedStream,
    state: PointerState,
}

impl AsFd for WlPointerSession {
    fn as_fd(&self) -> std::os::unix::prelude::BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

impl WlPointerSession {
    pub fn connect_from_env(namespace: &'static str) -> io::Result<Self> {
        Self::start(WlBufferedStream::connect_from_env()?, namespace)
    }

    pub fn start(mut stream: WlBufferedStream, namespace: &'static str) -> io::Result<Self> {
        stream.set_nonblocking_writes();
        let mut router = WlMessageRouter::new();
        let registry = WlDisplay::get_registry(stream.get_writer(), &mut router)?;
        let setup_callback = WlDisplay::schedule_sync(stream.get_writer(), &mut router)?;
        stream.write()?;
        Ok(Self {
            stream,
            state: PointerState::new(router, registry, setup_callback, namespace),
        })
    }

    // Covers every output with a backdrop to learn where the pointer is. True: a placement follows, at the latest
    // from "on_timeout". False: nothing to locate with (setup not done, no pointer, no outputs). "hide" removes the
    // backdrops: call it before mapping a surface of yours, or a backdrop could take its input.
    pub fn locate_pointer(&mut self) -> io::Result<bool> {
        let (_, mut writer) = self.stream.split();
        self.state.locate_pointer(&mut writer)
    }

    // Makes the compositor re-check the surface under a still pointer. Call it once a surface of yours has mapped
    // under the pointer, so its first click works without motion.
    pub fn recheck_pointer_focus(&mut self) -> io::Result<()> {
        let (_, mut writer) = self.stream.split();
        self.state.recheck_pointer_focus(&mut writer)
    }

    pub fn hide(&mut self) -> io::Result<()> {
        let (_, mut writer) = self.stream.split();
        self.state.hide(&mut writer)
    }

    pub fn try_next_event(&mut self) -> io::Result<Option<WlPointerPlacement>> {
        match Self::read_event(&mut self.stream, &mut self.state) {
            Ok(ev) => Ok(Some(ev)),
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.state.next_deadline()
    }

    pub fn on_timeout(&mut self, now: Instant) -> Option<WlPointerPlacement> {
        self.state.on_timeout(now)
    }

    pub fn flush(&mut self) -> io::Result<usize> {
        self.stream.write()
    }

    fn read_event(stream: &mut WlBufferedStream, state: &mut PointerState) -> io::Result<WlPointerPlacement> {
        let (mut reader, mut writer) = stream.split();
        loop {
            let msg = reader.read_next_message(ReadMode::NonBlock)?;
            if let Some(event) = match state.router.lookup_interface(msg.0.object_id)? {
                // No event on this connection carries fds, so late events for destroyed objects are dropped unread.
                Route::Destroyed(_) => None,
                Route::Live(interface) => state.handle_event(&mut writer, interface, msg)?,
            } {
                return Ok(event);
            }
        }
    }
}
