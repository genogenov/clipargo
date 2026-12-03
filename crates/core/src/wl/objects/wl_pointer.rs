use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{WlObject, wl_enum},
        wl_message_reader::WlMessageReader,
        wl_message_router::WlMessageRouter,
        wl_message_writer::WlMessageWriter,
    },
};

pub struct WlPointer {
    pub local_id: u32,
}
impl WlObject for WlPointer {
    type Ops = WlPointerOps;
    type Events = WlPointerEvents;
}

wl_enum! {
    pub enum WlPointerOps {
        SetCursor = 0,
        Release = 1,
    }
}

const ENTER: u16 = 0;
const LEAVE: u16 = 1;
const MOTION: u16 = 2;
const BUTTON: u16 = 3;
const AXIS: u16 = 4;

// Frame and the axis details start at wl_seat version 5, above the 3 bound.
wl_enum! {
    pub enum WlPointerEvents {
        Enter = ENTER,
        Leave = LEAVE,
        Motion = MOTION,
        Button = BUTTON,
        Axis = AXIS,
    }
}

const BUTTON_STATE_PRESSED: u32 = 1;

pub enum PointerEvent {
    // x and y are in the surface's coordinates.
    Enter { surface: u32, x: f64, y: f64 },
    Leave,
    Button { pressed: bool },
    // Motion and scrolling are not used.
    Other,
}

impl WlPointer {
    pub fn parse_message(opcode: u16, buffer: &[u8], _fds: &mut InFdBuffer) -> std::io::Result<PointerEvent> {
        let mut reader = WlMessageReader::new(buffer);
        let invalid = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("Failed to read pointer {what}"));
        match opcode {
            ENTER => {
                let (Some(_serial), Some(surface), Some(x), Some(y)) = (reader.u32(), reader.u32(), reader.fixed(), reader.fixed()) else {
                    return Err(invalid("enter"));
                };
                Ok(PointerEvent::Enter { surface, x, y })
            }
            LEAVE => Ok(PointerEvent::Leave),
            BUTTON => {
                let (Some(_serial), Some(_time), Some(_button), Some(state)) = (reader.u32(), reader.u32(), reader.u32(), reader.u32()) else {
                    return Err(invalid("button"));
                };
                Ok(PointerEvent::Button {
                    pressed: state == BUTTON_STATE_PRESSED,
                })
            }
            MOTION | AXIS => Ok(PointerEvent::Other),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }

    // Needs wl_seat version 3.
    pub fn release(self, writer: WlMessageWriter, router: &mut WlMessageRouter) -> std::io::Result<()> {
        writer.begin_message::<WlPointer>(WlPointerOps::Release, self.local_id)?.end()?;
        router.mark_destroyed(self.local_id)
    }
}
