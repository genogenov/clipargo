use std::{
    io::{self, Error, ErrorKind},
    os::fd::OwnedFd,
};

use crate::{
    BoundInterface, WlMessageRouter, WlSeat,
    ffi::fd::memfd,
    wl::{
        objects::{
            WlGlobal,
            wl_compositor::{WlCompositor, WlRegion},
            wl_layer_shell::ZwlrLayerShellV1,
            wl_registry::WlRegistry,
            wl_shm::WlBuffer,
            wl_shm::WlShm,
            wl_viewporter::WpViewporter,
        },
        wl_buffered_stream::WlStreamWriter,
    },
};

// Version 3 is the first with wl_pointer.release.
const MIN_SEAT_VERSION: u32 = 3;

pub(super) struct Globals {
    pub(super) compositor: BoundInterface<WlCompositor>,
    pub(super) viewporter: BoundInterface<WpViewporter>,
    pub(super) layer_shell: BoundInterface<ZwlrLayerShellV1>,
    pub(super) seat: BoundInterface<WlSeat>,
    // One transparent pixel, shown by every surface.
    pub(super) pixel: WlBuffer,
    // Takes the input of the surfaces that must never get any.
    pub(super) empty_region: WlRegion,
}

impl Globals {
    pub(super) fn bind(registry: &WlRegistry, writer: &mut WlStreamWriter<'_>, router: &mut WlMessageRouter) -> io::Result<Self> {
        let compositor = bind::<WlCompositor>(registry, writer, router)?;
        let shm = bind::<WlShm>(registry, writer, router)?;
        let viewporter = bind::<WpViewporter>(registry, writer, router)?;
        let layer_shell = bind::<ZwlrLayerShellV1>(registry, writer, router)?;
        let seat = bind::<WlSeat>(registry, writer, router)?;
        if seat.version < MIN_SEAT_VERSION {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("{} version {} is below {MIN_SEAT_VERSION}", WlSeat::NAME.str, seat.version),
            ));
        }

        // One transparent ARGB8888 pixel: 4 zero bytes.
        let pixel_file = memfd(c"clipargo-pixel")?;
        pixel_file.set_len(4)?;
        let pool = shm.create_pool(writer.get_writer(), router, OwnedFd::from(pixel_file), 4)?;
        let pixel = pool.create_buffer(writer.get_writer(), router, 1, 1, 4)?;
        pool.destroy(writer.get_writer(), router)?;
        let empty_region = compositor.create_region(writer.get_writer(), router)?;

        Ok(Self {
            compositor,
            viewporter,
            layer_shell,
            seat,
            pixel,
            empty_region,
        })
    }
}

fn bind<I: WlGlobal>(registry: &WlRegistry, writer: &mut WlStreamWriter<'_>, router: &mut WlMessageRouter) -> io::Result<BoundInterface<I>> {
    let global = registry
        .get::<I>()
        .ok_or_else(|| Error::new(ErrorKind::Unsupported, format!("this compositor does not support {}", I::NAME.str)))?;
    registry.bind(writer.get_writer(), router, global)
}
