use crate::wl::{
    objects::{NoEvents, WlGlobal, WlInterface, WlObject, WlStr, wl_compositor::WlSurface, wl_enum, wl_registry::BoundInterface, wl_str_bytes},
    wl_message_router::WlMessageRouter,
    wl_message_writer::WlMessageWriter,
};

#[derive(Debug, Clone, Copy)]
pub struct WpViewporter;
impl WlObject for WpViewporter {
    type Ops = WpViewporterOps;
    type Events = NoEvents;
}
impl WlGlobal for WpViewporter {
    const MAX_VERSION: u32 = 1;
    const NAME: WlStr = wl_str_bytes!("wp_viewporter");
    const INTERFACE: WlInterface = WlInterface::WpViewporter;
}

wl_enum! {
    pub enum WpViewporterOps {
        Destroy = 0,
        GetViewport = 1,
    }
}

impl BoundInterface<WpViewporter> {
    pub fn get_viewport(&self, writer: WlMessageWriter, router: &mut WlMessageRouter, surface: &WlSurface) -> std::io::Result<WlViewport> {
        let mut msg = writer.begin_message::<WpViewporter>(WpViewporterOps::GetViewport, self.local_id)?;
        let viewport_id = router.register_client(WlInterface::Viewport)?;
        msg.pack_new_object_id(&viewport_id)?;
        msg.pack_u32(surface.local_id)?;
        msg.end()?;
        Ok(WlViewport {
            local_id: viewport_id.commit(),
        })
    }
}

pub struct WlViewport {
    pub local_id: u32,
}
impl WlObject for WlViewport {
    type Ops = WlViewportOps;
    type Events = NoEvents;
}

wl_enum! {
    pub enum WlViewportOps {
        Destroy = 0,
        SetSource = 1,
        SetDestination = 2,
    }
}

impl WlViewport {
    // Both sizes must be positive: 0 is a protocol error unless both are -1 (unset).
    pub fn set_destination(&self, writer: WlMessageWriter, width: i32, height: i32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlViewport>(WlViewportOps::SetDestination, self.local_id)?;
        msg.pack_i32(width)?;
        msg.pack_i32(height)?;
        msg.end()
    }

    pub fn destroy(self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<()> {
        writer.begin_message::<WlViewport>(WlViewportOps::Destroy, self.local_id)?.end()?;
        router.mark_destroyed(self.local_id)
    }
}
