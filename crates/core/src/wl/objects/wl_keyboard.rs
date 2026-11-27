use std::os::fd::OwnedFd;

use crate::{
    fd_io::InFdBuffer,
    wl::{
        objects::{WlObject, wl_enum},
        wl_message_reader::WlMessageReader,
    },
};

pub struct WlKeyboard {
    pub local_id: u32,
}
impl WlObject for WlKeyboard {
    type Ops = WlKeyboardOps;
    type Events = WlKeyboardEvents;
}

// "release" needs wl_seat version 3, and we bind version 1, so the keyboard lives as long as the connection.
wl_enum! {
    pub enum WlKeyboardOps {
        Release = 0,
    }
}

const KEYMAP: u16 = 0;
const ENTER: u16 = 1;
const LEAVE: u16 = 2;
const KEY: u16 = 3;
const MODIFIERS: u16 = 4;
const REPEAT_INFO: u16 = 5;

wl_enum! {
    pub enum WlKeyboardEvents {
        Keymap = KEYMAP,
        Enter = ENTER,
        Leave = LEAVE,
        Key = KEY,
        Modifiers = MODIFIERS,
        RepeatInfo = REPEAT_INFO,
    }
}

pub const KEYMAP_FORMAT_XKB_V1: u32 = 1;

pub enum KeyboardEvent {
    Keymap { format: u32, fd: OwnedFd, size: u32 },
    // Focus, keys, modifiers and repeat info belong to the focused client, so they are not used.
    Other,
}

impl WlKeyboard {
    pub fn parse_message(opcode: u16, buffer: &[u8], fds: &mut InFdBuffer) -> std::io::Result<KeyboardEvent> {
        match opcode {
            KEYMAP => {
                let mut reader = WlMessageReader::new(buffer);
                let format = reader.u32();
                let size = reader.u32();
                // The fd is taken first, so it is closed even when the body is malformed.
                let fd = fds
                    .pop_in_fd()
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "Missing keymap fd"))?;
                let (Some(format), Some(size)) = (format, size) else {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Failed to read keymap"));
                };
                Ok(KeyboardEvent::Keymap { format, fd, size })
            }
            ENTER | LEAVE | KEY | MODIFIERS | REPEAT_INFO => Ok(KeyboardEvent::Other),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown opcode: {}", opcode),
            )),
        }
    }
}
