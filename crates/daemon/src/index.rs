use std::{
    cmp::max,
    collections::HashMap,
    io, mem,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender, SyncSender},
    },
};

use clipargo_core::{ContentKind, log_debug, log_error, log_info, log_warn};
use clipargo_ipc::protocol::{
    handshake::{ErrorCode, ErrorReply},
    v1::models::{Clear, ClearReply, Delete, DeleteReply, Pin, PinReply, Restore, RestoreReply},
};

use crate::{
    change_feed::{Change, ChangeFeed},
    image::{ImageJob, ImageSource},
    ipc::{
        ipc_requests::{IpcRequest, IpcRequestSender},
        message_handler::ReplyWaitHandle,
    },
    storage::{
        Data, Entry, TypeMeta,
        wal::log::{LogMsg, Restored},
    },
    thread_util::spawn_critical_thread,
    work_queue::WorkQueue,
};

pub enum IndexMsg {
    Insert {
        seq: u64,
        time_ms: u64,
        entry: Entry,
        done_signal: SyncSender<u64>,
    },
    SetThumb {
        id: u64,
        type_index: u32,
        meta: TypeMeta,
    },
    Touch {
        id: u64,
        seq: u64,
        time_ms: u64,
        reply: ReplyWaitHandle<Restore>,
    },
    Pin {
        id: u64,
        pinned: bool,
        reply: ReplyWaitHandle<Pin>,
    },
    Delete {
        id: u64,
        reply: ReplyWaitHandle<Delete>,
    },
    Clear {
        include_pinned: bool,
        reply: ReplyWaitHandle<Clear>,
    },
    // ends the index - the WAL then gets its last messages, syncs and ends too
    Shutdown,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub seq: u64,
    pub time_ms: u64,
    pub pinned: bool,
    pub entry: Arc<Entry>,
}
pub struct Snapshot {
    pub items: Vec<Item>,
}

#[derive(Clone)]
pub struct SnapshotHandle(Arc<Mutex<Arc<Snapshot>>>);

impl SnapshotHandle {
    pub fn get_clone(&self) -> Arc<Snapshot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn get(&self) -> MutexGuard<'_, Arc<Snapshot>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Index {
    current: Arc<Snapshot>,
    by_key: HashMap<u128, u64>,
    history_count_limit: usize,
    pinned_count: usize,
    shared: SnapshotHandle,
    log_sender: Sender<LogMsg>,
    img_queue: Arc<WorkQueue<ImageJob>>,
    payload_dir: Arc<Path>,
    change_feed: Arc<ChangeFeed>,
    request_sender: IpcRequestSender,
}

impl Index {
    fn run(mut self, rx: Receiver<IndexMsg>) {
        self.evict_on_start();
        // queue jobs for all items that currently do not have thumbs before we start indexing
        for item in self.current.items.iter().rev() {
            for job in self.image_jobs(&item.entry) {
                self.img_queue.push(job);
            }
        }

        while let Ok(msg) = rx.recv() {
            match msg {
                IndexMsg::Insert {
                    seq,
                    time_ms,
                    entry,
                    done_signal,
                } => self.insert(seq, time_ms, entry, done_signal),
                IndexMsg::SetThumb { id, type_index, meta } => self.set_thumb(id, type_index, meta),
                IndexMsg::Touch { id, seq, time_ms, reply } => {
                    let res = match self.touch(id, seq, time_ms) {
                        true => Ok(RestoreReply {}),
                        // evicted between the Wayland thread's lookup and here; the restore itself already happened.
                        false => Err(not_found_error(id)),
                    };
                    if let Err(e) = reply.signal_reply(res) {
                        log_debug!("Could not send restore reply for entry {id}: {e}");
                    }
                }
                IndexMsg::Pin { id, pinned, reply } => {
                    let res = self.pin(id, pinned).then_some(PinReply {}).ok_or_else(|| not_found_error(id));
                    if let Err(e) = reply.signal_reply(res) {
                        log_debug!("Could not send pin reply for entry {id}: {e}");
                    }
                }
                IndexMsg::Delete { id, reply } => {
                    let deleted = self.delete(id);
                    let res = deleted.then_some(DeleteReply {}).ok_or_else(|| not_found_error(id));
                    if let Err(e) = reply.signal_reply(res) {
                        log_debug!("Could not send delete reply for entry {id}: {e}");
                    }
                    if deleted {
                        self.notify_removed();
                    }
                }
                IndexMsg::Clear { include_pinned, reply } => {
                    let removed = self.clear(include_pinned);
                    if let Err(e) = reply.signal_reply(Ok(ClearReply { removed })) {
                        log_debug!("Could not send clear reply: {e}");
                    }
                    if removed > 0 {
                        self.notify_removed();
                    }
                }
                IndexMsg::Shutdown => return,
            }
        }
    }

    fn insert(&mut self, seq: u64, time_ms: u64, mut entry: Entry, done_signal: SyncSender<u64>) {
        if let Some(&id) = self.by_key.get(&entry.key) {
            // duplicate - move to front and drop the msg.
            if self.touch(id, seq, time_ms) {
                let _ = done_signal.try_send(id);
                return;
            }
            log_error!("Could not find id {id} in entries for duplicate - this is a bug. Inserting entry as new.")
        }

        let mut items = self.current.items.clone();
        entry.commit();
        self.by_key.insert(entry.key, entry.id);
        let entry_id = entry.id;
        let item = Item {
            seq,
            time_ms,
            pinned: false,
            entry: Arc::new(entry),
        };
        log_debug!("Added entry {:?}.", item);
        let added = Change::Added(item.clone());
        let jobs: Vec<_> = self.image_jobs(&item.entry).collect();
        items.insert(
            // insert just behind the next biggest seq num.
            items.partition_point(|x| x.seq > seq),
            item.clone(),
        );
        if let Err(e) = self.log_sender.send(LogMsg::Append(item)) {
            log_error!("Failed sending message to WAL: {e}");
        }

        let mut changes_vec = self.evict_over_limit(&mut items);

        let changes: &[Change] = {
            if !changes_vec.is_empty() {
                changes_vec.push(added);
                &changes_vec
            } else {
                &[added]
            }
        };

        log_debug!("Total entries {:?}.", items.len());
        self.publish(items, changes);

        for imgjob in jobs {
            log_debug!("Pushing Img processing job entry ID {} and type idx {}", imgjob.id, imgjob.type_index);
            self.img_queue.push(imgjob);
        }
        let _ = done_signal.try_send(entry_id);
    }

    // the oldest unpinned entries above the limit
    fn evict_over_limit(&mut self, items: &mut Vec<Item>) -> Vec<Change> {
        let mut changes = Vec::new();
        while items.len().saturating_sub(self.pinned_count) > self.history_count_limit {
            let Some(i) = items.iter().rposition(|it| !it.pinned) else {
                break;
            };

            let item = items.remove(i);
            self.remove_and_unpin(&item);
            log_debug!("Evicting stale entry: {:?}", item);

            changes.push(Change::Removed(item.entry.id));
            if let Err(e) = self.log_sender.send(LogMsg::Evict(item)) {
                log_error!("Failed sending message to WAL: {e}");
            }
        }
        changes
    }

    // in case a lowered history.limit is set, evict the oldest unpinned entries above the limit
    fn evict_on_start(&mut self) {
        if self.current.items.len().saturating_sub(self.pinned_count) <= self.history_count_limit {
            return;
        }
        let mut items = self.current.items.clone();
        let removed = self.evict_over_limit(&mut items);
        if !removed.is_empty() {
            log_info!(
                "history.limit is {}: removed the {} oldest entries",
                self.history_count_limit,
                removed.len()
            );
            self.publish(items, &removed);
        }
    }

    fn touch(&mut self, id: u64, seq: u64, time_ms: u64) -> bool {
        let Some(i) = self.current.items.iter().rposition(|x| x.entry.id == id) else {
            return false;
        };

        let mut items = self.current.items.clone();
        let mut item = items.remove(i);
        item.seq = max(item.seq, seq);
        item.time_ms = max(item.time_ms, time_ms);
        if let Err(e) = self.log_sender.send(LogMsg::Touch {
            id: item.entry.id,
            seq: item.seq,
            time_ms: item.time_ms,
        }) {
            log_error!("Failed sending touch message to WAL: {e}");
        }
        let change = Change::Updated(item.clone());
        items.insert(items.partition_point(|i| i.seq > item.seq), item);
        log_debug!("Total entries {:?}.", items.len());
        self.publish(items, &[change]);
        true
    }

    fn pin(&mut self, id: u64, pinned: bool) -> bool {
        let Some(pos) = self.current.items.iter().position(|i| i.entry.id == id) else {
            return false;
        };
        if self.current.items[pos].pinned == pinned {
            return true;
        }

        let mut items = self.current.items.clone();
        let item = &mut items[pos];
        item.pinned = pinned;
        if pinned {
            self.pinned_count += 1;
        } else {
            // unpinned over the limit - evicted by the next insert
            self.pinned_count -= 1;
        }
        if let Err(e) = self.log_sender.send(LogMsg::Pin { id, pinned }) {
            log_error!("Failed sending pin message to WAL: {e}");
        }
        let change = Change::Updated(item.clone());
        self.publish(items, &[change]);
        true
    }

    fn delete(&mut self, id: u64) -> bool {
        let Some(pos) = self.current.items.iter().position(|i| i.entry.id == id) else {
            return false;
        };

        let mut items = self.current.items.clone();
        let item = items.remove(pos);
        self.remove_and_unpin(&item);
        log_debug!("Deleting entry: {:?}", item);
        if let Err(e) = self.log_sender.send(LogMsg::Remove(vec![item])) {
            log_error!("Failed sending message to WAL: {e}");
        }
        self.publish(items, &[Change::Removed(id)]);
        true
    }

    fn clear(&mut self, include_pinned: bool) -> u64 {
        let (kept, removed): (Vec<Item>, Vec<Item>) = self.current.items.iter().cloned().partition(|i| i.pinned && !include_pinned);
        if removed.is_empty() {
            return 0;
        }

        for item in &removed {
            self.remove_and_unpin(item);
        }
        let count = removed.len() as u64;
        log_debug!("Clearing {count} entries.");
        if let Err(e) = self.log_sender.send(LogMsg::Remove(removed)) {
            log_error!("Failed sending message to WAL: {e}");
        }
        self.publish(kept, &[Change::Cleared]);
        count
    }

    fn remove_and_unpin(&mut self, item: &Item) {
        if self.by_key.get(&item.entry.key) == Some(&item.entry.id) {
            self.by_key.remove(&item.entry.key);
        }
        if item.pinned {
            self.pinned_count -= 1;
        }
    }

    // the wayland thread checks if it still offers a removed entry
    fn notify_removed(&self) {
        if let Err(e) = self.request_sender.send(IpcRequest::EntriesRemoved) {
            log_error!("Failed to notify the Wayland thread of removed entries: {e}");
        }
    }

    fn image_jobs<'a>(&'a self, entry: &'a Entry) -> impl Iterator<Item = ImageJob> + 'a {
        entry
            .types
            .iter()
            .enumerate()
            .filter(|(_, t)| t.meta.is_none() && ContentKind::from_mime(&t.mime).is_some_and(|k| k == ContentKind::Image))
            .map(|(i, t_img)| ImageJob {
                id: entry.id,
                type_index: i as u32,
                source: match t_img.data {
                    Data::Inline(ref items) => ImageSource::Inline(items.clone()),
                    Data::File(ref payload_file) => ImageSource::File(payload_file.payload_path(&self.payload_dir, entry.id)),
                },
            })
    }

    fn set_thumb(&mut self, id: u64, type_index: u32, meta: TypeMeta) {
        let Some(pos) = self.current.items.iter().position(|i| i.entry.id == id) else {
            log_debug!("Item with ID {id} not found in current items - possibly evicted - dropping set thumb msg");
            return;
        };

        let mut items = self.current.items.clone();

        let Some(item) = items.get_mut(pos) else {
            return;
        };
        let Some(entry) = item.entry.clone_with_meta_as_committed(type_index as usize, meta) else {
            log_warn!("Could not clone entry with ID {id} and type index {type_index} for set_thumb - dropping set thumb msg");
            return;
        };

        *item = Item {
            seq: item.seq,
            time_ms: item.time_ms,
            pinned: item.pinned,
            entry: Arc::new(entry),
        };

        if let Err(e) = self.log_sender.send(LogMsg::Thumb {
            item: item.clone(),
            type_index,
        }) {
            log_error!("Failed sending message to WAL: {e}");
        }

        let change = Change::Updated(item.clone());
        self.publish(items, &[change]);
    }

    fn publish(&mut self, items: Vec<Item>, changes: &[Change]) {
        self.current = Arc::new(Snapshot { items });
        // make sure to drop the old mutex guard,
        // so if there are old entries running cleanups (e.g. drop files) we do not gold the lock and snapshot.get_clone() doesnt wait except for this small swap in place.
        let old = mem::replace(&mut *self.shared.get(), self.current.clone());
        self.change_feed.publish(changes);
        // after the events - freeing a big snapshot takes a while
        drop(old);
    }
}

pub fn spawn_index(
    history_count_limit: usize,
    log_tx: Sender<LogMsg>,
    restored: Restored,
    img_queue: Arc<WorkQueue<ImageJob>>,
    payload_dir: Arc<Path>,
    change_feed: Arc<ChangeFeed>,
    request_sender: IpcRequestSender,
) -> io::Result<(Sender<IndexMsg>, SnapshotHandle)> {
    let (tx, rx) = mpsc::channel();

    let pinned_count = restored.items.iter().filter(|i| i.pinned).count();
    let current = Arc::new(Snapshot { items: restored.items });
    let handle = SnapshotHandle(Arc::new(Mutex::new(current.clone())));
    let index = Index {
        by_key: restored.by_key,
        current,
        history_count_limit,
        shared: handle.clone(),
        pinned_count,
        log_sender: log_tx,
        img_queue,
        payload_dir,
        change_feed,
        request_sender,
    };

    spawn_critical_thread("index", move || index.run(rx))?;
    Ok((tx, handle))
}

fn not_found_error(id: u64) -> ErrorReply {
    ErrorReply {
        code: ErrorCode::NotFound,
        message: format!("entry {id} not found"),
    }
}
