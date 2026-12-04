use std::{
    io::{self, Error, ErrorKind},
    time::{Duration, Instant},
};

use crate::{
    BoundInterface, WlDisplay, WlMessageReader, WlMessageRouter, WlSeat, log_debug,
    wl::{
        objects::{
            WlCallbackEvents, WlGlobal, WlInterface,
            wl_compositor::{SurfaceEvent, WlSurface},
            wl_display::DisplayEvent,
            wl_layer_shell::{LayerSurfaceEvent, WlLayerSurface},
            wl_output::{OutputEvent, WlOutput},
            wl_pointer::{PointerEvent, WlPointer},
            wl_registry::{RegistryEvent, RegistryInterface, WlRegistry},
            wl_seat::{CAPABILITY_POINTER, SeatEvent},
            wl_shm::{WlBuffer, WlShm},
        },
        pointer_session::{backdrop::Backdrop, dummy_surface::DummySurface, globals::Globals, wl_pointer_session_manager::WlPointerSessionEvent},
        wl_buffered_stream::{WlStreamWriter, WlWireMessage},
    },
};

// The compositor answers in 2 ms at p99 (measured on sway), and callers wait on it: longer would be noticed.
const LOCATE_TIMEOUT: Duration = Duration::from_millis(20);
// Version 4 is the first with the output name.
const MIN_OUTPUT_VERSION: u32 = 4;

pub(super) struct PointerState {
    pub(super) router: WlMessageRouter,
    registry: WlRegistry,
    namespace: &'static str,
    setup_callback: Option<u32>,
    globals: Option<Globals>,
    pointer: Option<WlPointer>,
    // The surface under the pointer.
    focus: Option<u32>,
    outputs: Vec<Output>,
    // The global name of the output "cover_outputs_except" left uncovered.
    uncovered_output: Option<u32>,
    dummy_surface: Option<DummySurface>,
    locating: Option<Locating>,
}

struct Output {
    output: BoundInterface<WlOutput>,
    global_name: u32,
    name: Option<Box<str>>,
    backdrop: Option<Backdrop>,
}

struct Locating {
    deadline: Instant,
    // True: placed by the pointer's enter on a backdrop. False: by the dummy surface's output.
    by_pointer: bool,
}

impl PointerState {
    pub(super) fn new(router: WlMessageRouter, registry: WlRegistry, setup_callback: u32, namespace: &'static str) -> Self {
        Self {
            router,
            registry,
            namespace,
            setup_callback: Some(setup_callback),
            globals: None,
            pointer: None,
            focus: None,
            outputs: Vec::new(),
            uncovered_output: None,
            dummy_surface: None,
            locating: None,
        }
    }

    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.locating.as_ref().map(|locating| locating.deadline)
    }

    pub(super) fn handle_event(
        &mut self,
        writer: &mut WlStreamWriter<'_>,
        interface: WlInterface,
        msg: WlWireMessage,
    ) -> io::Result<Option<WlPointerSessionEvent>> {
        let (header, body, fds) = msg;
        match interface {
            WlInterface::Callback => {
                if header.opcode != WlCallbackEvents::Done as u16 {
                    return Err(Error::other("Unknown opcode"));
                }
                if self.setup_callback == Some(header.object_id) {
                    self.setup_callback = None;
                    log_debug!("Pointer session registry: {:?}", self.registry);
                    // The pointer is asked for on the seat's "capabilities" event.
                    self.globals = Some(Globals::bind(&self.registry, writer, &mut self.router)?);
                }
                Ok(None)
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
            WlInterface::Registry => match self.registry.handle_event(&header, &mut WlMessageReader::new(body))? {
                Some(RegistryEvent::Output(global)) => {
                    self.bind_output(writer, global)?;
                    Ok(None)
                }
                Some(RegistryEvent::GlobalRemove { global_name }) => self.remove_output(writer, global_name),
                None => Ok(None),
            },
            WlInterface::Seat => {
                // A pointer asked for before the seat ever had one is a protocol error.
                if let SeatEvent::Capabilities { capabilities } = WlSeat::parse_message(header.opcode, body, fds)?
                    && let Some(globals) = &self.globals
                {
                    let has_pointer = capabilities & CAPABILITY_POINTER != 0;
                    if has_pointer && self.pointer.is_none() {
                        self.pointer = Some(globals.seat.get_pointer(writer.get_writer(), &mut self.router)?);
                    } else if !has_pointer && let Some(pointer) = self.pointer.take() {
                        self.focus = None;
                        pointer.release(writer.get_writer(), &mut self.router)?;
                        // Backdrops only report pointer clicks: without a pointer they only swallow touches.
                        for output in &mut self.outputs {
                            if let Some(backdrop) = output.backdrop.take() {
                                backdrop.destroy(writer, &mut self.router)?;
                            }
                        }
                    }
                }
                Ok(None)
            }
            WlInterface::Pointer => Ok(self.handle_pointer_event(WlPointer::parse_message(header.opcode, body, fds)?)),
            WlInterface::Output => {
                if let OutputEvent::Name { name } = WlOutput::parse_message(header.opcode, body, fds)?
                    && let Some(output) = self.outputs.iter_mut().find(|o| o.output.local_id == header.object_id)
                {
                    output.name = Some(String::from_utf8_lossy(name).into());
                }
                Ok(None)
            }
            WlInterface::Surface => {
                if let SurfaceEvent::Enter { output } = WlSurface::parse_message(header.opcode, body, fds)?
                    && let Some(dummy) = self.dummy_surface.as_mut()
                    && dummy.surface.local_id == header.object_id
                {
                    dummy.output = Some(output);
                    if self.locating.as_ref().is_some_and(|locating| !locating.by_pointer) {
                        return Ok(Some(self.place_at_dummy_output()));
                    }
                }
                Ok(None)
            }
            WlInterface::LayerSurface => {
                let event = WlLayerSurface::parse_message(header.opcode, body, fds)?;
                self.handle_layer_surface_event(writer, header.object_id, event)?;
                Ok(None)
            }
            WlInterface::Shm => WlShm::parse_message(header.opcode, body, fds).map(|_| None),
            WlInterface::Buffer => WlBuffer::parse_message(header.opcode, body, fds).map(|_| None),
            WlInterface::Compositor
            | WlInterface::Region
            | WlInterface::ShmPool
            | WlInterface::WpViewporter
            | WlInterface::Viewport
            | WlInterface::ZwlrLayerShell => Err(Error::other(format!("Unexpected event for {interface:?}"))),
            WlInterface::ExtDataControlManager
            | WlInterface::ZwlrDataControlManager
            | WlInterface::DataDeviceManager
            | WlInterface::DataControlDevice
            | WlInterface::DataControlSource
            | WlInterface::DataControlOffer
            | WlInterface::Keyboard
            | WlInterface::ZwpVirtualKeyboardManager
            | WlInterface::VirtualKeyboard
            | WlInterface::ZwlrForeignToplevelManager
            | WlInterface::ForeignToplevelHandle => Err(Error::other(format!("{interface:?} is not used on the pointer connection"))),
        }
    }

    // Backdrops on every output, then the dummy surface: the pointer's enter on a backdrop is the placement.
    pub(super) fn locate_pointer(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<bool> {
        self.locate(writer, true)
    }

    // Only the dummy surface: the output it enters is the placement.
    pub(super) fn locate_output(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<bool> {
        self.locate(writer, false)
    }

    fn locate(&mut self, writer: &mut WlStreamWriter<'_>, by_pointer: bool) -> io::Result<bool> {
        self.hide(writer)?;
        let Some(globals) = &self.globals else {
            return Ok(false);
        };
        // Without a pointer there is no click to catch.
        if self.pointer.is_none() || self.outputs.is_empty() {
            return Ok(false);
        }
        if by_pointer {
            for output in &mut self.outputs {
                output.backdrop = Some(Backdrop::create(writer, &mut self.router, globals, &output.output, self.namespace)?);
            }
        }
        self.dummy_surface = Some(DummySurface::create(writer, &mut self.router, globals, self.namespace)?);
        self.locating = Some(Locating {
            deadline: Instant::now() + LOCATE_TIMEOUT,
            by_pointer,
        });
        Ok(true)
    }

    pub(super) fn cover_outputs_except(&mut self, writer: &mut WlStreamWriter<'_>, except_output: &str) -> io::Result<()> {
        self.locating = None;
        self.destroy_dummy_surface(writer)?;
        self.uncovered_output = self
            .outputs
            .iter()
            .find(|o| o.name.as_deref() == Some(except_output))
            .map(|o| o.global_name);
        // Backdrops only report pointer clicks: without a pointer they only swallow touches.
        let (Some(globals), Some(_)) = (&self.globals, &self.pointer) else {
            return Ok(());
        };
        let mut created = false;
        for output in &mut self.outputs {
            if Some(output.global_name) == self.uncovered_output {
                if let Some(backdrop) = output.backdrop.take() {
                    backdrop.destroy(writer, &mut self.router)?;
                }
            // An output without its name yet could be the excepted one, so it stays uncovered.
            } else if output.backdrop.is_none() && output.name.is_some() {
                output.backdrop = Some(Backdrop::create(writer, &mut self.router, globals, &output.output, self.namespace)?);
                created = true;
            }
        }
        // Mapped after the new backdrops, so the one under a still pointer gets its enter. One connection, so in order.
        if created {
            self.dummy_surface = Some(DummySurface::create(writer, &mut self.router, globals, self.namespace)?);
        }
        Ok(())
    }

    // A dummy surface mapped after the caller's surface, so whatever surface is under a still pointer gets its enter.
    pub(super) fn recheck_pointer_focus(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<()> {
        if self.locating.is_some() {
            return Ok(());
        }
        self.destroy_dummy_surface(writer)?;
        if let Some(globals) = &self.globals
            && self.pointer.is_some()
        {
            self.dummy_surface = Some(DummySurface::create(writer, &mut self.router, globals, self.namespace)?);
        }
        Ok(())
    }

    pub(super) fn hide(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<()> {
        self.locating = None;
        self.destroy_dummy_surface(writer)?;
        for output in &mut self.outputs {
            if let Some(backdrop) = output.backdrop.take() {
                backdrop.destroy(writer, &mut self.router)?;
            }
        }
        self.focus = None;
        self.uncovered_output = None;
        Ok(())
    }

    pub(super) fn on_timeout(&mut self, now: Instant) -> Option<WlPointerSessionEvent> {
        let Some(locating) = &self.locating else {
            return None;
        };
        if now < locating.deadline {
            return None;
        }
        Some(self.place_at_dummy_output())
    }

    fn place_at_dummy_output(&mut self) -> WlPointerSessionEvent {
        let output = self
            .dummy_surface
            .as_ref()
            .and_then(|dummy| dummy.output)
            .and_then(|id| self.outputs.iter().find(|o| o.output.local_id == id))
            .and_then(|o| o.name.clone());
        self.locating = None;
        WlPointerSessionEvent::Placement { output, pointer: None }
    }

    fn handle_pointer_event(&mut self, event: PointerEvent) -> Option<WlPointerSessionEvent> {
        match event {
            PointerEvent::Enter { surface, x, y } => {
                self.focus = Some(surface);
                // Only while locating, and only a backdrop's enter is a placement.
                let output = self.locating.as_ref().and(self.backdrop_output(surface))?.name.clone();
                self.locating = None;
                Some(WlPointerSessionEvent::Placement {
                    output,
                    pointer: Some((x, y)),
                })
            }
            PointerEvent::Leave => {
                self.focus = None;
                None
            }
            // While locating, every output is covered: there is no outside yet.
            PointerEvent::Button { pressed: true }
                if self.locating.is_none() && self.focus.is_some_and(|surface| self.backdrop_output(surface).is_some()) =>
            {
                Some(WlPointerSessionEvent::ClickedOutside)
            }
            PointerEvent::Button { .. } | PointerEvent::Other => None,
        }
    }

    fn handle_layer_surface_event(&mut self, writer: &mut WlStreamWriter<'_>, id: u32, event: LayerSurfaceEvent) -> io::Result<()> {
        let Some(globals) = &self.globals else {
            return Err(Error::other(format!("Event for layer surface {id} before setup")));
        };
        let output = self
            .outputs
            .iter_mut()
            .find(|o| o.backdrop.as_ref().is_some_and(|b| b.layer.local_id == id));
        match (event, output) {
            (LayerSurfaceEvent::Configure { serial, width, height }, Some(output)) => {
                if let Some(backdrop) = &mut output.backdrop {
                    backdrop.configure(writer, &globals.pixel, serial, width, height)?;
                }
            }
            (LayerSurfaceEvent::Closed, Some(output)) => {
                if let Some(backdrop) = output.backdrop.take() {
                    backdrop.destroy(writer, &mut self.router)?;
                }
            }
            (LayerSurfaceEvent::Configure { serial, .. }, None) => {
                if let Some(dummy) = &mut self.dummy_surface
                    && dummy.layer.local_id == id
                {
                    dummy.serial = Some(serial);
                }
            }
            (LayerSurfaceEvent::Closed, None) => {
                if let Some(dummy) = self.dummy_surface.take_if(|dummy| dummy.layer.local_id == id) {
                    dummy.destroy(writer, &mut self.router)?;
                }
            }
        }
        self.map_dummy_surface_when_ready(writer)
    }

    fn bind_output(&mut self, writer: &mut WlStreamWriter<'_>, global: RegistryInterface<WlOutput>) -> io::Result<()> {
        if global.version < MIN_OUTPUT_VERSION {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("{} version {} is below {MIN_OUTPUT_VERSION}", WlOutput::NAME.str, global.version),
            ));
        }
        let output = self.registry.bind(writer.get_writer(), &mut self.router, global)?;
        self.outputs.push(Output {
            output,
            global_name: global.global_name,
            name: None,
            backdrop: None,
        });
        Ok(())
    }

    fn remove_output(&mut self, writer: &mut WlStreamWriter<'_>, global_name: u32) -> io::Result<Option<WlPointerSessionEvent>> {
        let Some(index) = self.outputs.iter().position(|o| o.global_name == global_name) else {
            return Ok(None);
        };
        let output = self.outputs.swap_remove(index);
        if let Some(backdrop) = output.backdrop {
            backdrop.destroy(writer, &mut self.router)?;
        }
        if let Some(dummy) = self.dummy_surface.as_mut()
            && dummy.output == Some(output.output.local_id)
        {
            dummy.output = None;
        }
        output.output.release(writer.get_writer(), &mut self.router)?;
        // The removed backdrop may have been the last one the dummy surface waited for.
        self.map_dummy_surface_when_ready(writer)?;
        if self.uncovered_output == Some(global_name) {
            self.uncovered_output = None;
            return Ok(Some(WlPointerSessionEvent::UncoveredOutputRemoved));
        }
        Ok(None)
    }

    fn destroy_dummy_surface(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<()> {
        if let Some(dummy) = self.dummy_surface.take() {
            dummy.destroy(writer, &mut self.router)?;
        }
        Ok(())
    }

    // The dummy surface maps last, so its map makes the compositor send the pointer enter to the backdrop under the pointer.
    fn map_dummy_surface_when_ready(&mut self, writer: &mut WlStreamWriter<'_>) -> io::Result<()> {
        let (Some(globals), Some(dummy)) = (&self.globals, self.dummy_surface.as_mut()) else {
            return Ok(());
        };
        if self.outputs.iter().any(|o| o.backdrop.as_ref().is_some_and(|b| !b.mapped)) {
            return Ok(());
        }
        dummy.map(writer, &globals.pixel)
    }

    fn backdrop_output(&self, surface: u32) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|o| o.backdrop.as_ref().is_some_and(|b| b.surface.local_id == surface))
    }
}
