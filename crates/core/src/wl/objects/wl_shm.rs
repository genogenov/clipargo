use std::os::fd::OwnedFd;

use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{NoEvents, WlGlobal, WlInterface, WlObject, WlStr, wl_enum, wl_registry::BoundInterface, wl_str_bytes},
        wl_message_router::WlMessageRouter,
        wl_message_writer::WlMessageWriter,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct WlShm;
impl WlObject for WlShm {
    type Ops = WlShmOps;
    type Events = WlShmEvents;
}
impl WlGlobal for WlShm {
    const MAX_VERSION: u32 = 1;
    const NAME: WlStr = wl_str_bytes!("wl_shm");
    const INTERFACE: WlInterface = WlInterface::Shm;
}

wl_enum! {
    pub enum WlShmOps {
        CreatePool = 0,
    }
}

const FORMAT: u16 = 0;

wl_enum! {
    pub enum WlShmEvents {
        Format = FORMAT,
    }
}

// Every compositor must support it, so the advertised formats are not checked.
const FORMAT_ARGB8888: u32 = 0;

impl WlShm {
    pub fn parse_message(opcode: u16, _buffer: &[u8], _fds: &mut InFdBuffer) -> std::io::Result<()> {
        match opcode {
            FORMAT => Ok(()),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }
}

impl BoundInterface<WlShm> {
    pub fn create_pool(&self, writer: WlMessageWriter, router: &mut WlMessageRouter, fd: OwnedFd, size: i32) -> std::io::Result<WlShmPool> {
        let mut msg = writer.begin_message::<WlShm>(WlShmOps::CreatePool, self.local_id)?;
        let pool_id = router.register_client(WlInterface::ShmPool)?;
        msg.pack_new_object_id(&pool_id)?;
        msg.pack_i32(size)?;
        msg.end_with_fd(fd)?;
        Ok(WlShmPool { local_id: pool_id.commit() })
    }
}

pub struct WlShmPool {
    pub local_id: u32,
}
impl WlObject for WlShmPool {
    type Ops = WlShmPoolOps;
    type Events = NoEvents;
}

wl_enum! {
    pub enum WlShmPoolOps {
        CreateBuffer = 0,
        Destroy = 1,
    }
}

impl WlShmPool {
    // An ARGB8888 buffer at offset 0.
    pub fn create_buffer(
        &self,
        writer: WlMessageWriter,
        router: &mut WlMessageRouter,
        width: i32,
        height: i32,
        stride: i32,
    ) -> std::io::Result<WlBuffer> {
        let mut msg = writer.begin_message::<WlShmPool>(WlShmPoolOps::CreateBuffer, self.local_id)?;
        let buffer_id = router.register_client(WlInterface::Buffer)?;
        msg.pack_new_object_id(&buffer_id)?;
        msg.pack_i32(0)?;
        msg.pack_i32(width)?;
        msg.pack_i32(height)?;
        msg.pack_i32(stride)?;
        msg.pack_u32(FORMAT_ARGB8888)?;
        msg.end()?;
        Ok(WlBuffer {
            local_id: buffer_id.commit(),
        })
    }

    // Its buffers stay valid: the compositor keeps the memory until the last one is destroyed.
    pub fn destroy(self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<()> {
        writer.begin_message::<WlShmPool>(WlShmPoolOps::Destroy, self.local_id)?.end()?;
        router.mark_destroyed(self.local_id)
    }
}

pub struct WlBuffer {
    pub local_id: u32,
}
impl WlObject for WlBuffer {
    type Ops = WlBufferOps;
    type Events = WlBufferEvents;
}

// One buffer is shared by every surface and lives as long as the connection, so it is never destroyed.
wl_enum! {
    pub enum WlBufferOps {
        Destroy = 0,
    }
}

const RELEASE: u16 = 0;

wl_enum! {
    pub enum WlBufferEvents {
        Release = RELEASE,
    }
}

impl WlBuffer {
    // "release" is ignored: the shared buffer is never written again.
    pub fn parse_message(opcode: u16, _buffer: &[u8], _fds: &mut InFdBuffer) -> std::io::Result<()> {
        match opcode {
            RELEASE => Ok(()),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }
}
