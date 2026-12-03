use std::io;

use crate::{
    WlMessageRouter,
    wl::{
        objects::{
            wl_compositor::WlSurface,
            wl_layer_shell::{Layer, WlLayerSurface},
            wl_shm::WlBuffer,
        },
        pointer_session::globals::Globals,
        wl_buffered_stream::WlStreamWriter,
    },
};

// Exists only to make the compositor tell us where the pointer is, without the user moving it.
// wlroots sends wl_pointer.enter when it re-checks which surface is under the cursor, and it does that on every
// layer surface map. But a surface's own map runs that check before the surface has a size, so the backdrop
// under a still pointer gets no enter. A later map runs the check again with every backdrop sized. This 1x1
// transparent surface on the background layer is that later map, so it is mapped only after every backdrop.
// Created without an output, it also lands where the compositor would put the popup, and its wl_surface.enter
// names that output: the placement when no pointer enter comes (hidden or no pointer).
pub(super) struct DummySurface {
    pub(super) surface: WlSurface,
    pub(super) layer: WlLayerSurface,
    // A configure held until every backdrop is mapped.
    pub(super) serial: Option<u32>,
    // The wl_output the compositor put the dummy surface on, the fallback placement.
    pub(super) output: Option<u32>,
}

impl DummySurface {
    pub(super) fn create(writer: &mut WlStreamWriter<'_>, router: &mut WlMessageRouter, globals: &Globals, namespace: &str) -> io::Result<Self> {
        let surface = globals.compositor.create_surface(writer.get_writer(), router)?;
        // Without an output, the compositor picks one, as it does for the popup.
        let layer = globals
            .layer_shell
            .get_layer_surface(writer.get_writer(), router, &surface, None, Layer::Background, namespace)?;
        layer.set_size(writer.get_writer(), 1, 1)?;
        surface.commit(writer.get_writer())?;
        Ok(Self {
            surface,
            layer,
            serial: None,
            output: None,
        })
    }

    // Answers the held configure, if there is one.
    pub(super) fn map(&mut self, writer: &mut WlStreamWriter<'_>, pixel: &WlBuffer) -> io::Result<()> {
        let Some(serial) = self.serial.take() else {
            return Ok(());
        };
        self.layer.ack_configure(writer.get_writer(), serial)?;
        self.surface.attach(writer.get_writer(), pixel)?;
        self.surface.damage(writer.get_writer(), 0, 0, 1, 1)?;
        self.surface.commit(writer.get_writer())
    }

    pub(super) fn destroy(self, writer: &mut WlStreamWriter<'_>, router: &mut WlMessageRouter) -> io::Result<()> {
        self.layer.destroy(writer.get_writer(), router)?;
        self.surface.destroy(writer.get_writer(), router)
    }
}
