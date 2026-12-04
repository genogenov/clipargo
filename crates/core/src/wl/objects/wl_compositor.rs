use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{NoEvents, WlGlobal, WlInterface, WlObject, WlStr, wl_enum, wl_registry::BoundInterface, wl_shm::WlBuffer, wl_str_bytes},
        wl_message_reader::WlMessageReader,
        wl_message_router::WlMessageRouter,
        wl_message_writer::WlMessageWriter,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct WlCompositor;
impl WlObject for WlCompositor {
    type Ops = WlCompositorOps;
    type Events = NoEvents;
}
impl WlGlobal for WlCompositor {
    // Version 1 has everything used. Version 6 would add the preferred scale and transform events.
    const MAX_VERSION: u32 = 1;
    const NAME: WlStr = wl_str_bytes!("wl_compositor");
    const INTERFACE: WlInterface = WlInterface::Compositor;
}

wl_enum! {
    pub enum WlCompositorOps {
        CreateSurface = 0,
        CreateRegion = 1,
    }
}

impl BoundInterface<WlCompositor> {
    // A new region is empty.
    pub fn create_region(&self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<WlRegion> {
        let mut msg = writer.begin_message::<WlCompositor>(WlCompositorOps::CreateRegion, self.local_id)?;
        let region_id = router.register_client(WlInterface::Region)?;
        msg.pack_new_object_id(&region_id)?;
        msg.end()?;
        Ok(WlRegion {
            local_id: region_id.commit(),
        })
    }

    pub fn create_surface(&self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<WlSurface> {
        let mut msg = writer.begin_message::<WlCompositor>(WlCompositorOps::CreateSurface, self.local_id)?;
        let surface_id = router.register_client(WlInterface::Surface)?;
        msg.pack_new_object_id(&surface_id)?;
        msg.end()?;
        Ok(WlSurface {
            local_id: surface_id.commit(),
        })
    }
}

pub struct WlSurface {
    pub local_id: u32,
}
impl WlObject for WlSurface {
    type Ops = WlSurfaceOps;
    type Events = WlSurfaceEvents;
}

wl_enum! {
    pub enum WlSurfaceOps {
        Destroy = 0,
        Attach = 1,
        Damage = 2,
        SetInputRegion = 5,
        Commit = 6,
    }
}

const ENTER: u16 = 0;
const LEAVE: u16 = 1;

wl_enum! {
    pub enum WlSurfaceEvents {
        Enter = ENTER,
        Leave = LEAVE,
    }
}

pub enum SurfaceEvent {
    Enter { output: u32 },
    Leave,
}

impl WlSurface {
    pub fn parse_message(opcode: u16, buffer: &[u8], _fds: &mut InFdBuffer) -> std::io::Result<SurfaceEvent> {
        match opcode {
            ENTER => {
                let output = WlMessageReader::new(buffer)
                    .u32()
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "Failed to read surface output"))?;
                Ok(SurfaceEvent::Enter { output })
            }
            LEAVE => Ok(SurfaceEvent::Leave),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }

    pub fn attach(&self, writer: WlMessageWriter, buffer: &WlBuffer) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlSurface>(WlSurfaceOps::Attach, self.local_id)?;
        msg.pack_u32(buffer.local_id)?;
        msg.pack_i32(0)?;
        msg.pack_i32(0)?;
        msg.end()
    }

    pub fn damage(&self, writer: WlMessageWriter, x: i32, y: i32, width: i32, height: i32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlSurface>(WlSurfaceOps::Damage, self.local_id)?;
        msg.pack_i32(x)?;
        msg.pack_i32(y)?;
        msg.pack_i32(width)?;
        msg.pack_i32(height)?;
        msg.end()
    }

    // The region is copied, so one region can serve every surface.
    pub fn set_input_region(&self, writer: WlMessageWriter, region: &WlRegion) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlSurface>(WlSurfaceOps::SetInputRegion, self.local_id)?;
        msg.pack_u32(region.local_id)?;
        msg.end()
    }

    pub fn commit(&self, writer: WlMessageWriter) -> std::io::Result<()> {
        writer.begin_message::<WlSurface>(WlSurfaceOps::Commit, self.local_id)?.end()
    }

    // The layer surface and the viewport go first, so no request ever targets a role without its surface.
    pub fn destroy(self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<()> {
        writer.begin_message::<WlSurface>(WlSurfaceOps::Destroy, self.local_id)?.end()?;
        router.mark_destroyed(self.local_id)
    }
}

// Lives as long as the connection, so it is never destroyed.
pub struct WlRegion {
    pub local_id: u32,
}
impl WlObject for WlRegion {
    type Ops = WlRegionOps;
    type Events = NoEvents;
}

wl_enum! {
    pub enum WlRegionOps {
        Destroy = 0,
        Add = 1,
        Subtract = 2,
    }
}
