use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{WlGlobal, WlInterface, WlObject, WlStr, wl_enum, wl_registry::BoundInterface, wl_str_bytes},
        wl_message_reader::WlMessageReader,
        wl_message_writer::WlMessageWriter,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct ZwlrForeignToplevelManagerV1;
impl WlObject for ZwlrForeignToplevelManagerV1 {
    type Ops = ZwlrForeignToplevelManagerOps;
    type Events = ZwlrForeignToplevelManagerEvents;
}
impl WlGlobal for ZwlrForeignToplevelManagerV1 {
    // Version 2 adds fullscreen and version 3 the parent event, neither is needed.
    const MAX_VERSION: u32 = 1;
    const NAME: WlStr = wl_str_bytes!("zwlr_foreign_toplevel_manager_v1");
    const INTERFACE: WlInterface = WlInterface::ZwlrForeignToplevelManager;
}

wl_enum! {
    pub enum ZwlrForeignToplevelManagerOps {
        Stop = 0,
    }
}

const TOPLEVEL: u16 = 0;
const FINISHED: u16 = 1;

wl_enum! {
    pub enum ZwlrForeignToplevelManagerEvents {
        Toplevel = TOPLEVEL,
        Finished = FINISHED,
    }
}

pub enum ForeignToplevelManagerEvent {
    Toplevel { new_id: u32 },
    // The compositor destroys the manager right after this event.
    Finished,
}

impl ZwlrForeignToplevelManagerV1 {
    pub fn parse_message(opcode: u16, buffer: &[u8], _fds: &mut InFdBuffer) -> std::io::Result<ForeignToplevelManagerEvent> {
        match opcode {
            TOPLEVEL => {
                let new_id = WlMessageReader::new(buffer)
                    .u32()
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "Failed to read toplevel new_id"))?;
                Ok(ForeignToplevelManagerEvent::Toplevel { new_id })
            }
            FINISHED => Ok(ForeignToplevelManagerEvent::Finished),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }
}

impl BoundInterface<ZwlrForeignToplevelManagerV1> {
    pub fn stop(&self, writer: WlMessageWriter) -> std::io::Result<()> {
        writer
            .begin_message::<ZwlrForeignToplevelManagerV1>(ZwlrForeignToplevelManagerOps::Stop, self.local_id)?
            .end()
    }
}

pub struct WlForeignToplevelHandle;
impl WlObject for WlForeignToplevelHandle {
    type Ops = WlForeignToplevelHandleOps;
    type Events = WlForeignToplevelHandleEvents;
}

wl_enum! {
    pub enum WlForeignToplevelHandleOps {
        SetMaximized = 0,
        UnsetMaximized = 1,
        SetMinimized = 2,
        UnsetMinimized = 3,
        Activate = 4,
        Close = 5,
        SetRectangle = 6,
        Destroy = 7,
    }
}

const TITLE: u16 = 0;
const APP_ID: u16 = 1;
const OUTPUT_ENTER: u16 = 2;
const OUTPUT_LEAVE: u16 = 3;
const STATE: u16 = 4;
const DONE: u16 = 5;
const CLOSED: u16 = 6;

wl_enum! {
    pub enum WlForeignToplevelHandleEvents {
        Title = TITLE,
        AppId = APP_ID,
        OutputEnter = OUTPUT_ENTER,
        OutputLeave = OUTPUT_LEAVE,
        State = STATE,
        Done = DONE,
        Closed = CLOSED,
    }
}

const STATE_ACTIVATED: u32 = 2;

pub enum ForeignToplevelHandleEvent<'a> {
    AppId { app_id: &'a [u8] },
    State { activated: bool },
    Done,
    Closed,
    // Title and outputs are not used.
    Other,
}

impl WlForeignToplevelHandle {
    pub fn parse_message<'a>(opcode: u16, buffer: &'a [u8], _fds: &mut InFdBuffer) -> std::io::Result<ForeignToplevelHandleEvent<'a>> {
        let mut reader = WlMessageReader::new(buffer);
        let invalid = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("Failed to read toplevel {what}"));
        match opcode {
            TITLE => reader.str().map(|_| ForeignToplevelHandleEvent::Other).ok_or_else(|| invalid("title")),
            APP_ID => reader
                .str()
                .map(|app_id| ForeignToplevelHandleEvent::AppId { app_id })
                .ok_or_else(|| invalid("app_id")),
            OUTPUT_ENTER | OUTPUT_LEAVE => reader.u32().map(|_| ForeignToplevelHandleEvent::Other).ok_or_else(|| invalid("output")),
            STATE => {
                let (states, rest) = reader.array().ok_or_else(|| invalid("state"))?.as_chunks::<4>();
                if !rest.is_empty() {
                    return Err(invalid("state"));
                }
                let activated = states.iter().any(|s| u32::from_ne_bytes(*s) == STATE_ACTIVATED);
                Ok(ForeignToplevelHandleEvent::State { activated })
            }
            DONE => Ok(ForeignToplevelHandleEvent::Done),
            CLOSED => Ok(ForeignToplevelHandleEvent::Closed),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }

    pub fn destroy(handle_id: u32, writer: WlMessageWriter) -> std::io::Result<()> {
        writer
            .begin_message::<WlForeignToplevelHandle>(WlForeignToplevelHandleOps::Destroy, handle_id)?
            .end()
    }
}
