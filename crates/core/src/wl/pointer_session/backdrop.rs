use std::io;

use crate::{
    BoundInterface, WlMessageRouter,
    wl::{
        objects::{
            wl_compositor::WlSurface,
            wl_layer_shell::{ANCHOR_ALL, Layer, WlLayerSurface},
            wl_output::WlOutput,
            wl_shm::WlBuffer,
            wl_viewporter::WlViewport,
        },
        pointer_session::globals::Globals,
        wl_buffered_stream::WlStreamWriter,
    },
};

// A transparent full-output surface above everything that turns clicks on the output into "ClickedOutside".
pub(super) struct Backdrop {
    pub(super) surface: WlSurface,
    viewport: WlViewport,
    pub(super) layer: WlLayerSurface,
    pub(super) mapped: bool,
}

impl Backdrop {
    pub(super) fn create(
        writer: &mut WlStreamWriter<'_>,
        router: &mut WlMessageRouter,
        globals: &Globals,
        output: &BoundInterface<WlOutput>,
        namespace: &str,
    ) -> io::Result<Self> {
        let surface = globals.compositor.create_surface(writer.get_writer(), router)?;
        let viewport = globals.viewporter.get_viewport(writer.get_writer(), router, &surface)?;
        let layer = globals
            .layer_shell
            .get_layer_surface(writer.get_writer(), router, &surface, Some(output), Layer::Overlay, namespace)?;
        layer.set_anchor(writer.get_writer(), ANCHOR_ALL)?;
        // Over panels too, instead of next to them.
        layer.set_exclusive_zone(writer.get_writer(), -1)?;
        surface.commit(writer.get_writer())?;
        Ok(Self {
            surface,
            viewport,
            layer,
            mapped: false,
        })
    }

    // Every configure is answered: sway sends several per surface and settles only when each is acked.
    pub(super) fn configure(&mut self, writer: &mut WlStreamWriter<'_>, pixel: &WlBuffer, serial: u32, width: u32, height: u32) -> io::Result<()> {
        // A zero size would be a viewporter protocol error, so such a configure is left unanswered.
        let (Ok(width @ 1..), Ok(height @ 1..)) = (i32::try_from(width), i32::try_from(height)) else {
            return Ok(());
        };
        self.layer.ack_configure(writer.get_writer(), serial)?;
        self.viewport.set_destination(writer.get_writer(), width, height)?;
        self.surface.attach(writer.get_writer(), pixel)?;
        self.surface.damage(writer.get_writer(), 0, 0, width, height)?;
        self.surface.commit(writer.get_writer())?;
        self.mapped = true;
        Ok(())
    }

    pub(super) fn destroy(self, writer: &mut WlStreamWriter<'_>, router: &mut WlMessageRouter) -> io::Result<()> {
        self.layer.destroy(writer.get_writer(), router)?;
        self.viewport.destroy(writer.get_writer(), router)?;
        self.surface.destroy(writer.get_writer(), router)
    }
}
