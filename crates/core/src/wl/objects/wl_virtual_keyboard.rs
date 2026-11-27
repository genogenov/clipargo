use std::os::fd::OwnedFd;

use crate::wl::{
    objects::{NoEvents, WlGlobal, WlInterface, WlObject, WlStr, wl_enum, wl_registry::BoundInterface, wl_str_bytes},
    wl_message_router::WlMessageRouter,
    wl_message_writer::WlMessageWriter,
};

#[derive(Debug, Clone, Copy)]
pub struct ZwpVirtualKeyboardManagerV1;
impl WlObject for ZwpVirtualKeyboardManagerV1 {
    type Ops = ZwpVirtualKeyboardManagerOps;
    type Events = NoEvents;
}
impl WlGlobal for ZwpVirtualKeyboardManagerV1 {
    const MAX_VERSION: u32 = 1;
    const NAME: WlStr = wl_str_bytes!("zwp_virtual_keyboard_manager_v1");
    const INTERFACE: WlInterface = WlInterface::ZwpVirtualKeyboardManager;
}

wl_enum! {
    pub enum ZwpVirtualKeyboardManagerOps {
        CreateVirtualKeyboard = 0,
    }
}

impl BoundInterface<ZwpVirtualKeyboardManagerV1> {
    pub fn create_virtual_keyboard(&self, writer: WlMessageWriter, router: &mut WlMessageRouter, seat_id: u32) -> std::io::Result<WlVirtualKeyboard> {
        let mut msg = writer.begin_message::<ZwpVirtualKeyboardManagerV1>(ZwpVirtualKeyboardManagerOps::CreateVirtualKeyboard, self.local_id)?;
        msg.pack_u32(seat_id)?;
        let keyboard_id = router.register_client(WlInterface::VirtualKeyboard)?;
        msg.pack_new_object_id(&keyboard_id)?;
        msg.end()?;
        Ok(WlVirtualKeyboard {
            local_id: keyboard_id.commit(),
        })
    }
}

pub struct WlVirtualKeyboard {
    pub local_id: u32,
}
impl WlObject for WlVirtualKeyboard {
    type Ops = WlVirtualKeyboardOps;
    type Events = NoEvents;
}

wl_enum! {
    pub enum WlVirtualKeyboardOps {
        Keymap = 0,
        Key = 1,
        Modifiers = 2,
        Destroy = 3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum KeyState {
    Released = 0,
    Pressed = 1,
}

impl WlVirtualKeyboard {
    pub fn keymap(&self, writer: WlMessageWriter, format: u32, fd: OwnedFd, size: u32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlVirtualKeyboard>(WlVirtualKeyboardOps::Keymap, self.local_id)?;
        msg.pack_u32(format)?;
        msg.pack_u32(size)?;
        msg.end_with_fd(fd)
    }

    pub fn key(&self, writer: WlMessageWriter, time_ms: u32, key: u32, state: KeyState) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlVirtualKeyboard>(WlVirtualKeyboardOps::Key, self.local_id)?;
        msg.pack_u32(time_ms)?;
        msg.pack_u32(key)?;
        msg.pack_u32(state as u32)?;
        msg.end()
    }

    pub fn modifiers(&self, writer: WlMessageWriter, depressed: u32, latched: u32, locked: u32, group: u32) -> std::io::Result<()> {
        let mut msg = writer.begin_message::<WlVirtualKeyboard>(WlVirtualKeyboardOps::Modifiers, self.local_id)?;
        msg.pack_u32(depressed)?;
        msg.pack_u32(latched)?;
        msg.pack_u32(locked)?;
        msg.pack_u32(group)?;
        msg.end()
    }

    pub fn destroy(self, writer: WlMessageWriter) -> std::io::Result<()> {
        writer
            .begin_message::<WlVirtualKeyboard>(WlVirtualKeyboardOps::Destroy, self.local_id)?
            .end()
    }
}
