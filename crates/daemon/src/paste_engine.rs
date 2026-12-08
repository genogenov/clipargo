use std::{
    fs::File,
    io::{self, ErrorKind},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::FileExt,
    },
    time::{Duration, Instant},
};

use clipargo_core::{KEYMAP_FORMAT_XKB_V1, KeyState, KeyStep, WlInputSession, WlInputSessionEvent, WlSessionManager, log_debug, log_error, log_info};
use clipargo_ipc::protocol::{
    handshake::{ErrorCode, ErrorReply},
    v1::models::{Paste, PasteReply, SentShortcut, Shortcut},
};
use xxhash_rust::xxh3::xxh3_64;

use crate::{
    config::{NumLockMask, UnknownAppPasteKeys},
    ipc::message_handler::ReplyWaitHandle,
    keymap_util,
};

pub const PASTE_TIMEOUT: Duration = Duration::from_millis(500);
pub const FOCUS_WAIT: Duration = Duration::from_millis(100);
pub const MAX_KEYMAP_SIZE: u32 = 1024 * 1024;
pub const RECONNECT_INTERVAL: Duration = Duration::from_secs(5);

const MOD_SHIFT: u32 = 1 << 0;
const MOD_LOCK: u32 = 1 << 1;
const MOD_CONTROL: u32 = 1 << 2;
// "Mod2", where every xkeyboard-config keymap puts NumLock.
const MOD_NUM_LOCK_DEFAULT: u32 = 1 << 4;

enum Stage {
    SelectionSync { callback_id: u32 },
    // After a reconnect the selection can be ready before the keymap.
    Keymap,
    // paste.delay_ms: until "PendingPaste::delay_until".
    Delay,
    FocusedApp { until: Instant },
}

struct PendingPaste {
    req: Paste,
    reply: ReplyWaitHandle<Paste>,
    stage: Stage,
    delay_until: Instant,
    deadline: Instant,
}

// The latest keymap the compositor sent. It is uploaded only when a paste needs it.
struct Keymap {
    format: u32,
    fd: OwnedFd,
    size: u32,
    hash: u64,
    num_lock_mask: u32,
    ctrl_key: Option<u32>,
    shift_key: Option<u32>,
}

struct Unavailable {
    reason: String,
    // None when the compositor lacks the protocol: reconnecting can't help.
    retry_at: Option<Instant>,
}

pub struct PasteSettings {
    /// The app_ids that get Ctrl+Shift+V, compared case-insensitively.
    pub terminals: Vec<String>,
    pub unknown_app: UnknownAppPasteKeys,
    /// The evdev code of the V key position.
    pub v_keycode: u32,
    /// The evdev codes of the Ctrl and Shift keys. None: found in the keymap.
    pub ctrl_keycode: Option<u32>,
    pub shift_keycode: Option<u32>,
    pub num_lock_mask: NumLockMask,
    /// Waited after the request before looking for the focused app, for compositors that give the focus back
    /// to the app late (COSMIC up to 150 ms after the popup closes).
    pub delay: Duration,
}

pub struct PasteEngine {
    settings: PasteSettings,
    session: Option<WlInputSession>,
    unavailable: Option<Unavailable>,
    has_toplevels: bool,
    keymap: Option<Keymap>,
    uploaded_hash: Option<u64>,
    pending: Option<PendingPaste>,
}

impl PasteEngine {
    pub fn start(settings: PasteSettings) -> Self {
        let mut engine = Self {
            settings,
            session: None,
            unavailable: None,
            has_toplevels: false,
            keymap: None,
            uploaded_hash: None,
            pending: None,
        };
        engine.connect();
        engine
    }

    fn connect(&mut self) {
        match WlInputSession::connect_from_env() {
            Ok(session) => {
                self.session = Some(session);
                self.unavailable = None;
            }
            Err(e) => self.disable("input connection failed", e),
        }
    }

    pub fn as_fd(&self) -> Option<BorrowedFd<'_>> {
        self.session.as_ref().map(|s| s.as_fd())
    }

    pub fn has_pending_writes(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.has_pending_writes())
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| match p.stage {
            Stage::FocusedApp { until } => until.min(p.deadline),
            Stage::Delay => p.delay_until.min(p.deadline),
            Stage::SelectionSync { .. } | Stage::Keymap => p.deadline,
        })
    }

    pub fn flush(&mut self) {
        if let Some(Err(e)) = self.session.as_mut().map(|s| s.flush()) {
            self.disable("input connection failed", e);
        }
    }

    pub fn request(&mut self, data_session: &mut WlSessionManager, req: Paste, reply: ReplyWaitHandle<Paste>) {
        if self.pending.is_some() {
            return reply_unavailable(reply, "a paste is already running".into());
        }
        if let Some(unavailable) = &self.unavailable {
            if !unavailable.retry_at.is_some_and(|at| Instant::now() >= at) {
                return reply_unavailable(reply, unavailable.reason.clone());
            }
            log_info!("Reconnecting the input connection");
            self.connect();
            if let Some(unavailable) = &self.unavailable {
                return reply_unavailable(reply, unavailable.reason.clone());
            }
        }

        // The selection is set on the other connection: its sync makes sure it is set before the keys arrive.
        match data_session.schedule_sync() {
            Ok(callback_id) => {
                let now = Instant::now();
                self.pending = Some(PendingPaste {
                    req,
                    reply,
                    stage: Stage::SelectionSync { callback_id },
                    delay_until: now + self.settings.delay,
                    deadline: now + self.settings.delay + PASTE_TIMEOUT,
                })
            }
            Err(e) => {
                log_error!("Failed to sync the data control connection before a paste: {e}");
                reply_unavailable(reply, format!("sync failed: {e}"));
            }
        }
    }

    pub fn on_sync_done(&mut self, callback_id: u32) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        if !matches!(pending.stage, Stage::SelectionSync { callback_id: id } if id == callback_id) {
            return;
        }
        if self.keymap.is_none() {
            pending.stage = Stage::Keymap;
            return;
        }
        self.wait_for_delay();
    }

    fn wait_for_delay(&mut self) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        if Instant::now() < pending.delay_until {
            pending.stage = Stage::Delay;
            return;
        }
        self.find_focused_app();
    }

    fn find_focused_app(&mut self) {
        if !self.has_toplevels {
            return self.type_paste(None);
        }
        if let Some(pending) = &mut self.pending {
            pending.stage = Stage::FocusedApp {
                until: Instant::now() + FOCUS_WAIT,
            };
        }
        if let Some(Err(e)) = self.session.as_mut().map(|s| s.query_focused_app()) {
            self.disable("focus query failed", e);
        }
    }

    pub fn on_timeout(&mut self, now: Instant) {
        let Some(pending) = &self.pending else {
            return;
        };
        if now >= pending.deadline {
            self.end_focus_query();
            if let Some(pending) = self.pending.take() {
                reply_unavailable(pending.reply, "the compositor did not answer".into());
            }
        } else if matches!(pending.stage, Stage::Delay) && now >= pending.delay_until {
            self.find_focused_app();
        } else if matches!(pending.stage, Stage::FocusedApp { until } if now >= until) {
            log_debug!("No focused app reported in {FOCUS_WAIT:?}, pasting anyway");
            self.end_focus_query();
            self.type_paste(None);
        }
    }

    pub fn handle_events(&mut self) {
        loop {
            let event = match self.session.as_mut().map(|s| s.try_next_event()) {
                Some(Ok(Some(event))) => event,
                Some(Ok(None)) | None => return,
                Some(Err(e)) => return self.disable("input connection failed", e),
            };
            match event {
                WlInputSessionEvent::Ready { has_toplevels } => {
                    log_debug!("Input connection ready, focused app known: {has_toplevels}");
                    self.has_toplevels = has_toplevels;
                }
                WlInputSessionEvent::Keymap { format, fd, size } => self.on_keymap(format, fd, size),
                WlInputSessionEvent::FocusedApp { app_id } => {
                    if matches!(
                        self.pending,
                        Some(PendingPaste {
                            stage: Stage::FocusedApp { .. },
                            ..
                        })
                    ) {
                        self.type_paste(app_id.map(String::from));
                    }
                }
            }
        }
    }

    fn on_keymap(&mut self, format: u32, fd: OwnedFd, size: u32) {
        if format != KEYMAP_FORMAT_XKB_V1 || size == 0 || size > MAX_KEYMAP_SIZE {
            log_info!("Ignoring keymap with format {format} and size {size}");
            return;
        }
        let file = File::from(fd);
        let mut text = vec![0; size as usize];
        // "read_at" leaves the file offset alone, which the compositor shares with every client.
        if let Err(e) = file.read_exact_at(&mut text, 0) {
            log_error!("Failed to read the keymap: {e}");
            return;
        }
        let hash = xxh3_64(&text);
        if self.keymap.as_ref().is_some_and(|k| k.hash == hash) {
            return;
        }
        let found = keymap_util::scan(&text);
        let num_lock_mask = match self.settings.num_lock_mask {
            NumLockMask::Auto => found.num_lock_mask.unwrap_or(MOD_NUM_LOCK_DEFAULT),
            NumLockMask::Mod1 => 1 << 3,
            NumLockMask::Mod2 => 1 << 4,
            NumLockMask::Mod3 => 1 << 5,
            NumLockMask::Mod4 => 1 << 6,
            NumLockMask::Mod5 => 1 << 7,
        };
        let ctrl_key = self.settings.ctrl_keycode.or(found.ctrl_key);
        let shift_key = self.settings.shift_keycode.or(found.shift_key);
        log_debug!("New keymap of {size} bytes, NumLock mask {num_lock_mask:#x}, Ctrl key {ctrl_key:?}, Shift key {shift_key:?}");
        self.keymap = Some(Keymap {
            format,
            fd: file.into(),
            size,
            hash,
            num_lock_mask,
            ctrl_key,
            shift_key,
        });
        // The first one goes up at once, so the first paste doesn't pay for creating the virtual keyboard.
        if self.uploaded_hash.is_none()
            && let Err(e) = self.upload_keymap_if_changed()
        {
            return self.disable("keymap upload failed", e);
        }
        if matches!(self.pending, Some(PendingPaste { stage: Stage::Keymap, .. })) {
            self.wait_for_delay();
        }
    }

    // Later keymaps go up only when a paste needs them. That skips the ones other virtual keyboards bring
    // and take away again: the user's own is back by the time they pick, since their key press brings it.
    fn upload_keymap_if_changed(&mut self) -> io::Result<()> {
        let (Some(keymap), Some(session)) = (&self.keymap, self.session.as_mut()) else {
            return Ok(());
        };
        if self.uploaded_hash == Some(keymap.hash) {
            return Ok(());
        }
        session.set_keymap(keymap.format, keymap.fd.try_clone()?, keymap.size)?;
        self.uploaded_hash = Some(keymap.hash);
        log_debug!("Uploaded the keymap of {} bytes", keymap.size);
        Ok(())
    }

    fn type_paste(&mut self, app_id: Option<String>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let Some(keymap) = &self.keymap else {
            return reply_unavailable(pending.reply, "no keymap yet".into());
        };
        let shortcut = pending.req.shortcut.or_else(|| match &app_id {
            Some(app_id) if self.settings.terminals.iter().any(|t| t.eq_ignore_ascii_case(app_id)) => Some(Shortcut::CtrlShiftV),
            Some(_) => Some(Shortcut::CtrlV),
            None => match self.settings.unknown_app {
                UnknownAppPasteKeys::CtrlV => Some(Shortcut::CtrlV),
                UnknownAppPasteKeys::CtrlShiftV => Some(Shortcut::CtrlShiftV),
                UnknownAppPasteKeys::None => None,
            },
        });
        let Some(shortcut) = shortcut else {
            return reply_unavailable(pending.reply, "the focused app is unknown and paste.unknown_app is \"none\"".into());
        };
        let locked = if pending.req.caps_lock { MOD_LOCK } else { 0 } | if pending.req.num_lock { keymap.num_lock_mask } else { 0 };
        let group = pending.req.layout.unwrap_or(0);
        let v = self.settings.v_keycode;
        let press = |key| KeyStep::Key {
            key,
            state: KeyState::Pressed,
        };
        let release = |key| KeyStep::Key {
            key,
            state: KeyState::Released,
        };
        let modifiers = |depressed| KeyStep::Modifiers {
            depressed,
            latched: 0,
            locked,
            group,
        };
        // Ctrl and Shift are pressed around V like on a real keyboard: some compositors (COSMIC 1.12) clear the
        // modifiers only on a key release. Without those keys in the keymap, the modifiers alone, which the others go by.
        let steps: &[KeyStep] = match (shortcut, keymap.ctrl_key, keymap.shift_key) {
            (Shortcut::CtrlV, Some(ctrl), _) => &[press(ctrl), modifiers(MOD_CONTROL), press(v), release(v), release(ctrl), modifiers(0)],
            (Shortcut::CtrlShiftV, Some(ctrl), Some(shift)) => &[
                press(ctrl),
                press(shift),
                modifiers(MOD_CONTROL | MOD_SHIFT),
                press(v),
                release(v),
                release(shift),
                release(ctrl),
                modifiers(0),
            ],
            (Shortcut::CtrlV, ..) => &[modifiers(MOD_CONTROL), press(v), release(v), modifiers(0)],
            (Shortcut::CtrlShiftV, ..) => &[modifiers(MOD_CONTROL | MOD_SHIFT), press(v), release(v), modifiers(0)],
        };
        let typed = self.upload_keymap_if_changed().and_then(|()| {
            let session = self.session.as_mut().ok_or_else(|| io::Error::other("input connection is gone"))?;
            session.type_keys(steps)?;
            session.flush().map(|_| ())
        });
        if let Err(e) = typed {
            reply_unavailable(pending.reply, format!("typing failed: {e}"));
            return self.disable("typing failed", e);
        }
        let sent = match shortcut {
            Shortcut::CtrlV => SentShortcut::CtrlV,
            Shortcut::CtrlShiftV => SentShortcut::CtrlShiftV,
        };
        log_debug!("Pasted with {sent:?} into {app_id:?}");
        if let Err(e) = pending.reply.signal_reply(Ok(PasteReply { app_id, shortcut: sent })) {
            log_error!("Failed to send the paste reply: {e}");
        }
    }

    fn end_focus_query(&mut self) {
        if let Some(Err(e)) = self.session.as_mut().map(|s| s.end_focus_query()) {
            self.disable("focus query failed", e);
        }
    }

    // Any input error only turns auto-paste off: recording and restoring go on.
    // A later Paste reconnects, at most once per "RECONNECT_INTERVAL", unless the compositor lacks the protocol.
    fn disable(&mut self, what: &str, e: io::Error) {
        let reason = format!("{what}: {e}");
        let retry_at = (e.kind() != ErrorKind::Unsupported).then(|| Instant::now() + RECONNECT_INTERVAL);
        log_error!(
            "Auto paste is unavailable: {reason}{}",
            if retry_at.is_some() { "" } else { ", for good" }
        );
        self.session = None;
        self.keymap = None;
        self.uploaded_hash = None;
        self.has_toplevels = false;
        if let Some(pending) = self.pending.take() {
            reply_unavailable(pending.reply, reason.clone());
        }
        self.unavailable = Some(Unavailable { reason, retry_at });
    }
}

fn reply_unavailable(reply: ReplyWaitHandle<Paste>, message: String) {
    if let Err(e) = reply.signal_reply(Err(ErrorReply {
        code: ErrorCode::Unavailable,
        message,
    })) {
        log_error!("Failed to send the paste reply: {e}");
    }
}
