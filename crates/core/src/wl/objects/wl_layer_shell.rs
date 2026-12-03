use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{
            NoEvents, WlGlobal, WlInterface, WlObject, WlStr, wl_compositor::WlSurface, wl_enum, wl_output::WlOutput, wl_registry::BoundInterface,
            wl_str_bytes,
        },
        wl_message_reader::WlMessageReader,
        wl_message_router::WlMessageRouter,
        wl_message_writer::WlMessageWriter,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct ZwlrLayerShellV1;
impl WlObject for ZwlrLayerShellV1 {
    type Ops = ZwlrLayerShellOps;
    type Events = NoEvents;
}
impl WlGlobal for ZwlrLayerShellV1 {
    // Later versions add set_layer, on-demand keyboard focus and the exclusive edge, none of them used.
    const MAX_VERSION: u32 = 1;
    const NAME: WlStr = wl_str_bytes!("zwlr_layer_shell_v1");
    const INTERFACE: WlInterface = WlInterface::ZwlrLayerShell;
}

wl_enum! {
    pub enum ZwlrLayerShellOps {
        GetLayerSurface = 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Layer {
    Background = 0,
    Overlay = 3,
}

// pub const ANCHOR_ALL: u32 = 0b1111;

impl BoundInterface<ZwlrLayerShellV1> {
    // Without an output the compositor picks one, usually the focused one. Keyboard interactivity defaults to none.
    pub fn get_layer_surface(
        &self,
        writer: WlMessageWriter,
        router: &mut WlMessageRouter,
        surface: &WlSurface,
        output: Option<&BoundInterface<WlOutput>>,
        layer: Layer,
        namespace: &str,
    ) -> std::io::Result<WlLayerSurface> {
        let mut msg = writer.begin_message::<ZwlrLayerShellV1>(ZwlrLayerShellOps::GetLayerSurface, self.local_id)?;
        let layer_surface_id = router.register_client(WlInterface::LayerSurface)?;
        msg.pack_new_object_id(&layer_surface_id)?;
        msg.pack_u32(surface.local_id)?;
        msg.pack_u32(output.map_or(0, |output| output.local_id))?;
        msg.pack_u32(layer as u32)?;
        msg.pack_str(namespace)?;
        msg.end()?;
        Ok(WlLayerSurface {
            local_id: layer_surface_id.commit(),
        })
    }
}

pub struct WlLayerSurface {
    pub local_id: u32,
}
impl WlObject for WlLayerSurface {
    type Ops = WlLayerSurfaceOps;
    type Events = WlLayerSurfaceEvents;
}

wl_enum! {
    pub enum WlLayerSurfaceOps {
        SetSize = 0,
        SetAnchor = 1,
        SetExclusiveZone = 2,
        AckConfigure = 6,
        Destroy = 7,
    }
}

const CONFIGURE: u16 = 0;
const CLOSED: u16 = 1;

wl_enum! {
    pub enum WlLayerSurfaceEvents {
        Configure = CONFIGURE,
        Closed = CLOSED,
    }
}

pub enum LayerSurfaceEvent {
    Configure { serial: u32, width: u32, height: u32 },
    // The compositor no longer shows the surface, e.g. its output went away. Only "destroy" is left to do.
    Closed,
}

impl WlLayerSurface {
    pub fn parse_message(opcode: u16, buffer: &[u8], _fds: &mut InFdBuffer) -> std::io::Result<LayerSurfaceEvent> {
        match opcode {
            CONFIGURE => {
                let mut reader = WlMessageReader::new(buffer);
                let (Some(serial), Some(width), Some(height)) = (reader.u32(), reader.u32(), reader.u32()) else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "Failed to read layer surface configure",
                    ));
                };
                Ok(LayerSurfaceEvent::Configure { serial, width, height })
            }
            CLOSED => Ok(LayerSurfaceEvent::Closed),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }

    pub fn set_size(&self, writer: WlMessageWriter, width: u32, height: u32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlLayerSurface>(WlLayerSurfaceOps::SetSize, self.local_id)?;
        msg.pack_u32(width)?;
        msg.pack_u32(height)?;
        msg.end()
    }

    pub fn set_anchor(&self, writer: WlMessageWriter, anchor: u32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlLayerSurface>(WlLayerSurfaceOps::SetAnchor, self.local_id)?;
        msg.pack_u32(anchor)?;
        msg.end()
    }

    // -1: the surface covers exclusive zones (panels) instead of being moved out of them.
    pub fn set_exclusive_zone(&self, writer: WlMessageWriter, zone: i32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlLayerSurface>(WlLayerSurfaceOps::SetExclusiveZone, self.local_id)?;
        msg.pack_i32(zone)?;
        msg.end()
    }

    pub fn ack_configure(&self, writer: WlMessageWriter, serial: u32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlLayerSurface>(WlLayerSurfaceOps::AckConfigure, self.local_id)?;
        msg.pack_u32(serial)?;
        msg.end()
    }

    pub fn destroy(self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<()> {
        writer.begin_message::<WlLayerSurface>(WlLayerSurfaceOps::Destroy, self.local_id)?.end()?;
        router.mark_destroyed(self.local_id)
    }
}
