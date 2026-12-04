use std::{
    io,
    os::fd::{AsFd, BorrowedFd},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

use clipleaf_core::{ContentKind, ffi::event_fd::EventFd};
use clipleaf_ipc::protocol::v1::models::{Paste, Restore};

use crate::ipc::message_handler::ReplyWaitHandle;

pub enum IpcRequest {
    /// `kind` None: every stored type
    Restore {
        id: u64,
        kind: Option<ContentKind>,
        reply: ReplyWaitHandle<Restore>,
    },
    Paste {
        req: Paste,
        reply: ReplyWaitHandle<Paste>,
    },
    EntriesRemoved,
}

#[derive(Clone)]
pub struct IpcRequestSender {
    tx: Sender<IpcRequest>,
    signal: Arc<EventFd>,
}

impl IpcRequestSender {
    pub fn send(&self, req: IpcRequest) -> io::Result<()> {
        self.tx.send(req).map_err(|_| io::Error::other("Wayland thread is gone"))?;
        self.signal.signal()
    }
}

pub struct IpcRequestQueue {
    rx: Receiver<IpcRequest>,
    signal: Arc<EventFd>,
}

impl IpcRequestQueue {
    pub fn reset_wait_event(&self) -> io::Result<u64> {
        self.signal.drain()
    }

    pub fn try_next(&self) -> Option<IpcRequest> {
        self.rx.try_recv().ok()
    }
}

impl AsFd for IpcRequestQueue {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.signal.as_fd()
    }
}

pub fn ipc_request_channel() -> io::Result<(IpcRequestSender, IpcRequestQueue)> {
    let (tx, rx) = mpsc::channel();
    let signal = Arc::new(EventFd::new()?);
    Ok((IpcRequestSender { tx, signal: signal.clone() }, IpcRequestQueue { rx, signal }))
}
