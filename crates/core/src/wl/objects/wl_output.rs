use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{WlGlobal, WlInterface, WlObject, WlStr, wl_enum, wl_registry::BoundInterface, wl_str_bytes},
        wl_message_reader::WlMessageReader,
        wl_message_router::WlMessageRouter,
        wl_message_writer::WlMessageWriter,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct WlOutput;
impl WlObject for WlOutput {
    type Ops = WlOutputOps;
    type Events = WlOutputEvents;
}
impl WlGlobal for WlOutput {
    // Version 4 is the first with "name", the connector GTK reports as the monitor's.
    const MAX_VERSION: u32 = 4;
    const NAME: WlStr = wl_str_bytes!("wl_output");
    const INTERFACE: WlInterface = WlInterface::Output;
}

wl_enum! {
    pub enum WlOutputOps {
        Release = 0,
    }
}

const GEOMETRY: u16 = 0;
const MODE: u16 = 1;
const DONE: u16 = 2;
const SCALE: u16 = 3;
const NAME: u16 = 4;
const DESCRIPTION: u16 = 5;

wl_enum! {
    pub enum WlOutputEvents {
        Geometry = GEOMETRY,
        Mode = MODE,
        Done = DONE,
        Scale = SCALE,
        Name = NAME,
        Description = DESCRIPTION,
    }
}

pub enum OutputEvent<'a> {
    // Sent once, before the first "done".
    Name { name: &'a [u8] },
    // Geometry, modes, scale and description are not used.
    Other,
}

impl WlOutput {
    pub fn parse_message<'a>(opcode: u16, buffer: &'a [u8], _fds: &mut InFdBuffer) -> std::io::Result<OutputEvent<'a>> {
        match opcode {
            NAME => {
                let name = WlMessageReader::new(buffer)
                    .str()
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "Failed to read output name"))?;
                Ok(OutputEvent::Name { name })
            }
            GEOMETRY | MODE | DONE | SCALE | DESCRIPTION => Ok(OutputEvent::Other),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }
}

impl BoundInterface<WlOutput> {
    // Needs version 3, which the version 4 the session requires has.
    pub fn release(self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<()> {
        writer.begin_message::<WlOutput>(WlOutputOps::Release, self.local_id)?.end()?;
        router.mark_destroyed(self.local_id)
    }
}
