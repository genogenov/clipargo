//! Which history entry each selection holds now, for `SubscribeReply` and `SelectionChanged`.

use std::{
    num::NonZeroU64,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::change_feed::{Change, ChangeFeed};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selections {
    pub clipboard: Option<u64>,
    pub primary: Option<u64>,
}

#[derive(Clone)]
pub struct SelectionHandle {
    state: Arc<[AtomicU64; 2]>,
    change_feed: Arc<ChangeFeed>,
}

impl SelectionHandle {
    pub fn new(change_feed: Arc<ChangeFeed>) -> Self {
        Self {
            state: Arc::default(),
            change_feed,
        }
    }

    /// Each selection is read on its own: a change between the two loads also arrives as an event.
    pub fn get(&self) -> Selections {
        let load = |slot: &AtomicU64| NonZeroU64::new(slot.load(Ordering::Acquire)).map(NonZeroU64::get);
        Selections {
            clipboard: load(&self.state[0]),
            primary: load(&self.state[1]),
        }
    }

    /// Written only by the Wayland thread, after the index has published the entry `id` (so a client that hears about the selection already finds the entry).
    pub fn set(&self, is_primary: bool, id: Option<u64>) {
        let slot = &self.state[is_primary as usize];
        let raw = id.unwrap_or(0);
        // A plain load and store: this is the only thread that writes.
        if slot.load(Ordering::Relaxed) == raw {
            return;
        }
        slot.store(raw, Ordering::Release);
        self.change_feed.publish(&[Change::Selection { is_primary, id }]);
    }
}
