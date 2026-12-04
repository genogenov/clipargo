use std::{
    io::{self, Error, ErrorKind},
    os::fd::{AsFd, OwnedFd},
};

use crate::{
    BoundInterface, WlBufferedStream, WlDisplay, WlMessageReader, WlMessageRouter, WlSeat,
    fd_io::InFdBuffer,
    ffi::time::monotonic_now,
    log_debug,
    unix_fd_stream::ReadMode,
    wl::{
        objects::{
            WlCallbackEvents, WlGlobal, WlInterface,
            wl_display::DisplayEvent,
            wl_foreign_toplevel::{ForeignToplevelHandleEvent, ForeignToplevelManagerEvent, WlForeignToplevelHandle, ZwlrForeignToplevelManagerV1},
            wl_keyboard::{KeyboardEvent, WlKeyboard},
            wl_registry::WlRegistry,
            wl_seat::{CAPABILITY_KEYBOARD, SeatEvent},
            wl_virtual_keyboard::{KeyState, WlVirtualKeyboard, ZwpVirtualKeyboardManagerV1},
        },
        wl_buffered_stream::{WlStreamWriter, WlWireMessage},
        wl_message_router::Route,
        wl_message_writer::WlMessageWriter,
    },
};

#[derive(Debug)]
pub enum WlInputSessionEvent {
    Ready { has_toplevels: bool },
    Keymap { format: u32, fd: OwnedFd, size: u32 },
    FocusedApp { app_id: Option<Box<str>> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStep {
    Key { key: u32, state: KeyState },
    Modifiers { depressed: u32, latched: u32, locked: u32, group: u32 },
}

pub struct WlInputSession {
    stream: WlBufferedStream,
    state: InputState,
}

struct InputState {
    router: WlMessageRouter,
    registry: WlRegistry,
    setup_callback: Option<u32>,
    seat: Option<BoundInterface<WlSeat>>,
    keyboard_requested: bool,
    keyboard_manager: Option<BoundInterface<ZwpVirtualKeyboardManagerV1>>,
    virtual_keyboard: Option<WlVirtualKeyboard>,
    focus_query: Option<FocusQuery>,
}

struct FocusQuery {
    manager: BoundInterface<ZwlrForeignToplevelManagerV1>,
    // Cleared when the initial state of every toplevel has arrived.
    callback: Option<u32>,
    // The compositor may end the manager on its own, and a "stop" to it then would be a protocol error.
    finished: bool,
    toplevels: Vec<Toplevel>,
}

struct Toplevel {
    id: u32,
    app_id: Option<Box<str>>,
    activated: bool,
}

impl AsFd for WlInputSession {
    fn as_fd(&self) -> std::os::unix::prelude::BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

impl WlInputSession {
    pub fn connect_from_env() -> io::Result<Self> {
        Self::start(WlBufferedStream::connect_from_env()?)
    }

    pub fn start(mut stream: WlBufferedStream) -> io::Result<Self> {
        stream.set_nonblocking_writes();
        let mut router = WlMessageRouter::new();
        let registry = WlDisplay::get_registry(stream.get_writer(), &mut router)?;
        let setup_callback = WlDisplay::schedule_sync(stream.get_writer(), &mut router)?;
        stream.write()?;
        Ok(Self {
            stream,
            state: InputState {
                router,
                registry,
                setup_callback: Some(setup_callback),
                seat: None,
                keyboard_requested: false,
                keyboard_manager: None,
                virtual_keyboard: None,
                focus_query: None,
            },
        })
    }

    pub fn try_next_event(&mut self) -> io::Result<Option<WlInputSessionEvent>> {
        match Self::read_event(&mut self.stream, &mut self.state) {
            Ok(ev) => Ok(Some(ev)),
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(err) => Err(err),
        }
    }

    // The first call creates the virtual keyboard, later calls replace its keymap.
    pub fn set_keymap(&mut self, format: u32, fd: OwnedFd, size: u32) -> io::Result<()> {
        if self.state.virtual_keyboard.is_none() {
            let manager = self
                .state
                .keyboard_manager
                .as_ref()
                .ok_or_else(|| Error::other("input session is not ready"))?;
            let seat = self.state.seat.as_ref().ok_or_else(|| Error::other("input session is not ready"))?;
            let keyboard = manager.create_virtual_keyboard(self.stream.get_writer(), &mut self.state.router, seat.local_id)?;
            self.state.virtual_keyboard = Some(keyboard);
        }
        if let Some(keyboard) = &self.state.virtual_keyboard {
            keyboard.keymap(self.stream.get_writer(), format, fd, size)?;
        }
        Ok(())
    }

    pub fn type_keys(&mut self, steps: &[KeyStep]) -> io::Result<()> {
        let keyboard = self.state.virtual_keyboard.as_ref().ok_or_else(|| Error::other("no keymap set"))?;
        // Input timestamps are CLOCK_MONOTONIC milliseconds that wrap at u32, like a physical keyboard's.
        let time_ms = monotonic_now().as_millis() as u32;
        for step in steps {
            match *step {
                KeyStep::Key { key, state } => keyboard.key(self.stream.get_writer(), time_ms, key, state)?,
                KeyStep::Modifiers {
                    depressed,
                    latched,
                    locked,
                    group,
                } => keyboard.modifiers(self.stream.get_writer(), depressed, latched, locked, group)?,
            }
        }
        Ok(())
    }

    // Answers with "FocusedApp" once a toplevel is activated, which may take until the focus moves.
    // The caller decides how long to wait and then calls "end_focus_query".
    pub fn query_focused_app(&mut self) -> io::Result<()> {
        if self.state.focus_query.is_some() {
            return Err(Error::other("a focus query is already running"));
        }
        let global = self.state.registry.get::<ZwlrForeignToplevelManagerV1>().ok_or_else(|| {
            Error::new(
                ErrorKind::Unsupported,
                format!("this compositor does not support {}", ZwlrForeignToplevelManagerV1::NAME.str),
            )
        })?;
        let manager = self.state.registry.bind(self.stream.get_writer(), &mut self.state.router, global)?;
        let callback = WlDisplay::schedule_sync(self.stream.get_writer(), &mut self.state.router)?;
        self.state.focus_query = Some(FocusQuery {
            manager,
            callback: Some(callback),
            finished: false,
            toplevels: Vec::new(),
        });
        Ok(())
    }

    pub fn end_focus_query(&mut self) -> io::Result<()> {
        let (_, mut writer) = self.stream.split();
        self.state.end_focus_query(&mut writer)
    }

    pub fn flush(&mut self) -> io::Result<usize> {
        self.stream.write()
    }

    pub fn has_pending_writes(&self) -> bool {
        self.stream.has_pending_writes()
    }

    fn read_event(stream: &mut WlBufferedStream, state: &mut InputState) -> io::Result<WlInputSessionEvent> {
        let (mut reader, mut writer) = stream.split();
        loop {
            let msg = reader.read_next_message(ReadMode::NonBlock)?;
            if let Some(event) = match state.router.lookup_interface(msg.0.object_id)? {
                Route::Destroyed(WlInterface::ForeignToplevelHandle) => {
                    WlForeignToplevelHandle::parse_message(msg.0.opcode, msg.1, msg.2)?;
                    None
                }
                Route::Destroyed(other) => return Err(io::Error::other(format!("destroyed {other:?} not supported"))),
                Route::Live(interface) => state.handle_event(&mut writer, interface, msg)?,
            } {
                return Ok(event);
            }
        }
    }
}

impl InputState {
    fn handle_event(
        &mut self,
        writer: &mut WlStreamWriter<'_>,
        interface: WlInterface,
        msg: WlWireMessage,
    ) -> io::Result<Option<WlInputSessionEvent>> {
        let (header, body, fds) = msg;
        match interface {
            WlInterface::Callback => {
                if header.opcode != WlCallbackEvents::Done as u16 {
                    return Err(Error::other("Unknown opcode"));
                }
                if self.setup_callback == Some(header.object_id) {
                    self.setup_callback = None;
                    return self.finish_setup(writer).map(Some);
                }
                match &mut self.focus_query {
                    Some(query) if query.callback == Some(header.object_id) => {
                        query.callback = None;
                        self.answer_focus_query(writer)
                    }
                    _ => Ok(None),
                }
            }
            WlInterface::Display => match WlDisplay::parse_message(header.opcode, body) {
                Some(DisplayEvent::Error {
                    target_object_id,
                    error_code,
                    error_msg,
                }) => Err(Error::other(format!(
                    "Received error message from Wayland socket: target_object_id={}, error_code={}, message={}",
                    target_object_id, error_code, error_msg
                ))),
                Some(DisplayEvent::DeleteId { id }) => {
                    self.router.free_client(id);
                    Ok(None)
                }
                None => Ok(None),
            },
            WlInterface::Registry => {
                self.registry.handle_event(&header, &mut WlMessageReader::new(body))?;
                Ok(None)
            }
            WlInterface::Seat => {
                // A keyboard made before the seat has one stays inert, so it is asked for only once the seat has one.
                if let SeatEvent::Capabilities { capabilities } = WlSeat::parse_message(header.opcode, body, fds)?
                    && capabilities & CAPABILITY_KEYBOARD != 0
                    && !self.keyboard_requested
                    && let Some(seat) = &self.seat
                {
                    seat.get_keyboard(writer.get_writer(), &mut self.router)?;
                    self.keyboard_requested = true;
                }
                Ok(None)
            }
            WlInterface::Keyboard => match WlKeyboard::parse_message(header.opcode, body, fds)? {
                KeyboardEvent::Keymap { format, fd, size } => Ok(Some(WlInputSessionEvent::Keymap { format, fd, size })),
                KeyboardEvent::Other => Ok(None),
            },
            WlInterface::ZwpVirtualKeyboardManager | WlInterface::VirtualKeyboard => Err(Error::other(format!("Unexpected event for {interface:?}"))),
            WlInterface::ZwlrForeignToplevelManager => match ZwlrForeignToplevelManagerV1::parse_message(header.opcode, body, fds)? {
                ForeignToplevelManagerEvent::Toplevel { new_id } => {
                    self.router.register_server_object(WlInterface::ForeignToplevelHandle, new_id)?;
                    match &mut self.focus_query {
                        Some(query) if query.manager.local_id == header.object_id => query.toplevels.push(Toplevel {
                            id: new_id,
                            app_id: None,
                            activated: false,
                        }),
                        // A stopped manager can still announce toplevels until "finished" arrives.
                        _ => self.destroy_toplevel(writer.get_writer(), new_id)?,
                    }
                    Ok(None)
                }
                // The compositor destroys the manager and sends "delete_id".
                ForeignToplevelManagerEvent::Finished => {
                    if let Some(query) = self.focus_query.as_mut().filter(|q| q.manager.local_id == header.object_id) {
                        query.finished = true;
                    }
                    Ok(None)
                }
            },
            WlInterface::ForeignToplevelHandle => self.handle_toplevel_event(writer, header.object_id, header.opcode, body, fds),
            WlInterface::ExtDataControlManager
            | WlInterface::ZwlrDataControlManager
            | WlInterface::DataDeviceManager
            | WlInterface::DataControlDevice
            | WlInterface::DataControlSource
            | WlInterface::DataControlOffer
            | WlInterface::Compositor
            | WlInterface::Surface
            | WlInterface::Shm
            | WlInterface::ShmPool
            | WlInterface::Buffer
            | WlInterface::WpViewporter
            | WlInterface::Viewport
            | WlInterface::ZwlrLayerShell
            | WlInterface::LayerSurface
            | WlInterface::Output
            | WlInterface::Pointer
            | WlInterface::Region => Err(Error::other(format!("{interface:?} is not used on the input connection"))),
        }
    }

    fn handle_toplevel_event(
        &mut self,
        writer: &mut WlStreamWriter<'_>,
        id: u32,
        opcode: u16,
        body: &[u8],
        fds: &mut InFdBuffer,
    ) -> io::Result<Option<WlInputSessionEvent>> {
        let event = WlForeignToplevelHandle::parse_message(opcode, body, fds)?;
        // Live handles only exist while their query runs, the others are destroyed right away.
        let query = self
            .focus_query
            .as_mut()
            .ok_or_else(|| Error::other(format!("Event for toplevel {id} outside a focus query")))?;
        let index = query
            .toplevels
            .iter()
            // A new toplevel's events follow its announcement, so the search from the back finds it first.
            .rposition(|t| t.id == id)
            .ok_or_else(|| Error::other(format!("Event for unknown toplevel {id}")))?;
        match event {
            ForeignToplevelHandleEvent::AppId { app_id } => query.toplevels[index].app_id = Some(String::from_utf8_lossy(app_id).into()),
            ForeignToplevelHandleEvent::State { activated } => query.toplevels[index].activated = activated,
            ForeignToplevelHandleEvent::Done if query.callback.is_none() && query.toplevels[index].activated => {
                return self.answer_focus_query(writer);
            }
            ForeignToplevelHandleEvent::Done | ForeignToplevelHandleEvent::Other => {}
            ForeignToplevelHandleEvent::Closed => {
                query.toplevels.swap_remove(index);
                self.destroy_toplevel(writer.get_writer(), id)?;
            }
        }
        Ok(None)
    }

    fn finish_setup(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<WlInputSessionEvent> {
        log_debug!("Input session registry: {:?}", self.registry);
        let seat = self
            .registry
            .get::<WlSeat>()
            .ok_or_else(|| Error::new(ErrorKind::NotFound, "wl_seat not found"))?;
        let manager = self.registry.get::<ZwpVirtualKeyboardManagerV1>().ok_or_else(|| {
            Error::new(
                ErrorKind::Unsupported,
                format!("this compositor does not support {}", ZwpVirtualKeyboardManagerV1::NAME.str),
            )
        })?;
        let seat = self.registry.bind(writer.get_writer(), &mut self.router, seat)?;
        self.keyboard_manager = Some(self.registry.bind(writer.get_writer(), &mut self.router, manager)?);
        // The keyboard is asked for on the seat's "capabilities" event, and its keymap arrives even without focus.
        self.seat = Some(seat);
        Ok(WlInputSessionEvent::Ready {
            has_toplevels: self.registry.get::<ZwlrForeignToplevelManagerV1>().is_some(),
        })
    }

    // Answers with the activated toplevel, if there is one, and then ends the query.
    fn answer_focus_query(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<Option<WlInputSessionEvent>> {
        let Some(query) = &mut self.focus_query else {
            return Ok(None);
        };
        let Some(index) = query.toplevels.iter().position(|t| t.activated) else {
            return Ok(None);
        };
        let app_id = query.toplevels[index].app_id.take();
        self.end_focus_query(writer)?;
        Ok(Some(WlInputSessionEvent::FocusedApp { app_id }))
    }

    fn end_focus_query(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<()> {
        let Some(query) = self.focus_query.take() else {
            return Ok(());
        };
        for toplevel in &query.toplevels {
            self.destroy_toplevel(writer.get_writer(), toplevel.id)?;
        }
        if query.finished {
            return Ok(());
        }
        query.manager.stop(writer.get_writer())
    }

    fn destroy_toplevel(&mut self, writer: WlMessageWriter, id: u32) -> io::Result<()> {
        WlForeignToplevelHandle::destroy(id, writer)?;
        self.router.mark_destroyed(id)
    }
}
