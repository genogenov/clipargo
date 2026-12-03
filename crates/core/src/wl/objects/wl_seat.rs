use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{
            WlGlobal, WlInterface, WlObject, WlStr, wl_enum, wl_keyboard::WlKeyboard, wl_pointer::WlPointer, wl_registry::BoundInterface,
            wl_str_bytes,
        },
        wl_message_reader::WlMessageReader,
        wl_message_router::WlMessageRouter,
        wl_message_writer::WlMessageWriter,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct WlSeat;
impl WlObject for WlSeat {
    type Ops = WlSeatOps;
    type Events = WlSeatEvents;
}
impl WlGlobal for WlSeat {
    // Version 3 is the first with wl_pointer.release.
    const MAX_VERSION: u32 = 3;
    const NAME: WlStr = wl_str_bytes!("wl_seat");
    const INTERFACE: WlInterface = WlInterface::Seat;
}

wl_enum! {
    pub enum WlSeatOps {
        GetPointer = 0,
        GetKeyboard = 1,
        GetTouch = 2,
        Release = 3,
    }
}

const CAPABILITIES: u16 = 0;
const NAME: u16 = 1;

wl_enum! {
    pub enum WlSeatEvents {
        Capabilities = CAPABILITIES,
        Name = NAME,
    }
}

// pub const CAPABILITY_POINTER: u32 = 1;
pub const CAPABILITY_KEYBOARD: u32 = 1 << 1;

pub enum SeatEvent {
    Capabilities { capabilities: u32 },
    Name,
}

impl WlSeat {
    pub fn parse_message(opcode: u16, buffer: &[u8], _fds: &mut InFdBuffer) -> std::io::Result<SeatEvent> {
        let mut reader = WlMessageReader::new(buffer);
        match opcode {
            CAPABILITIES => {
                let capabilities = reader
                    .u32()
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "Failed to read seat capabilities"))?;
                Ok(SeatEvent::Capabilities { capabilities })
            }
            NAME => Ok(SeatEvent::Name),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }
}

impl BoundInterface<WlSeat> {
    // Asking before the seat ever had a pointer is a protocol error, so only after a "capabilities" with CAPABILITY_POINTER.
    pub fn get_pointer(&self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<WlPointer> {
        let mut msg = writer.begin_message::<WlSeat>(WlSeatOps::GetPointer, self.local_id)?;
        let pointer_id = router.register_client(WlInterface::Pointer)?;
        msg.pack_new_object_id(&pointer_id)?;
        msg.end()?;
        Ok(WlPointer {
            local_id: pointer_id.commit(),
        })
    }

    pub fn get_keyboard(&self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<WlKeyboard> {
        let mut msg = writer.begin_message::<WlSeat>(WlSeatOps::GetKeyboard, self.local_id)?;
        let keyboard_id = router.register_client(WlInterface::Keyboard)?;
        msg.pack_new_object_id(&keyboard_id)?;
        msg.end()?;
        Ok(WlKeyboard {
            local_id: keyboard_id.commit(),
        })
    }
}
