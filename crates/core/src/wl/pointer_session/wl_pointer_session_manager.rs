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

#[derive(Debug)]
pub enum WlPointerSessionEvent {
    // The output the pointer is on, with the pointer in that output's logical coordinates. From "locate_output", or
    // when no pointer enter comes in time: the output the compositor picks for a surface created without one, if it
    // told, and no pointer.
    Placement { output: Option<Box<str>>, pointer: Option<(f64, f64)> },
    // A pointer press on a backdrop.
    ClickedOutside,
    // The output "cover_outputs_except" left uncovered went away.
    UncoveredOutputRemoved,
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

    // Covers every output with a backdrop to learn where the pointer is. True: a "Placement" follows, at the
    // latest from "on_timeout". False: nothing to locate with (setup not done, no pointer, no outputs).
    pub fn locate_pointer(&mut self) -> io::Result<bool> {
        let (_, mut writer) = self.stream.split();
        self.state.locate_pointer(&mut writer)
    }

    // Like "locate_pointer", but for the output the compositor picks for a surface created without one: no
    // backdrops, and the "Placement" carries no pointer.
    pub fn locate_output(&mut self) -> io::Result<bool> {
        let (_, mut writer) = self.stream.split();
        self.state.locate_output(&mut writer)
    }

    // Backdrops on every output but the given one, so a click on any other output is reported. Call it before
    // mapping a surface on the given output: a backdrop mapped later on that output would be above it.
    pub fn cover_outputs_except(&mut self, except_output: &str) -> io::Result<()> {
        let (_, mut writer) = self.stream.split();
        self.state.cover_outputs_except(&mut writer, except_output)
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

    pub fn try_next_event(&mut self) -> io::Result<Option<WlPointerSessionEvent>> {
        match Self::read_event(&mut self.stream, &mut self.state) {
            Ok(ev) => Ok(Some(ev)),
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.state.next_deadline()
    }

    pub fn on_timeout(&mut self, now: Instant) -> Option<WlPointerSessionEvent> {
        self.state.on_timeout(now)
    }

    pub fn flush(&mut self) -> io::Result<usize> {
        self.stream.write()
    }

    pub fn has_pending_writes(&self) -> bool {
        self.stream.has_pending_writes()
    }

    fn read_event(stream: &mut WlBufferedStream, state: &mut PointerState) -> io::Result<WlPointerSessionEvent> {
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
