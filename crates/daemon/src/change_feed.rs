//! Hands every change a client can see to the subscribed IPC connections, as it happens. The code
//! that makes a change states it; a connection only encodes what it receives.
//!
//! Each connection has its own bounded queue and wake fd, so a producer never blocks.
//! A full queue drops the subscriber - its connection sees the disconnect and starts over.

use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError, Weak,
    mpsc::{self, Receiver, SyncSender},
};

use clipleaf_core::{ffi::event_fd::EventFd, log_error};

use crate::index::Item;

const MAX_QUEUED_CHANGES: usize = 1024;

#[derive(Clone, Debug)]
pub enum Change {
    Added(Item),
    Updated(Item),
    Removed(u64),
    Selection { is_primary: bool, id: Option<u64> },
}

struct Subscriber {
    changes: SyncSender<Change>,
    /// Weak: a closed connection's fd is not kept open; it is dropped on the next publish.
    signal: Weak<EventFd>,
}

#[derive(Default)]
pub struct ChangeFeed {
    subscribers: Mutex<Vec<Subscriber>>,
}

impl ChangeFeed {
    /// Every change published after this returns is in the queue.
    pub fn subscribe(&self, signal: &Arc<EventFd>) -> Receiver<Change> {
        let (tx, rx) = mpsc::sync_channel(MAX_QUEUED_CHANGES);
        self.lock().push(Subscriber {
            changes: tx,
            signal: Arc::downgrade(signal),
        });
        rx
    }

    pub fn publish(&self, changes: &[Change]) {
        if changes.is_empty() {
            return;
        }
        self.lock().retain(|subscriber| {
            let Some(signal) = subscriber.signal.upgrade() else {
                return false;
            };
            // full or gone - either way it is dropped, but still woken to notice
            let keep = changes.iter().all(|change| subscriber.changes.try_send(change.clone()).is_ok());
            if let Err(e) = signal.signal() {
                log_error!("Failed to wake a subscriber: {e}");
            }
            keep
        });
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Subscriber>> {
        self.subscribers.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
