use std::{
    io,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, TryRecvError},
    },
};

use clipleaf_core::{
    ContentKind,
    ffi::event_fd::EventFd,
    log_error,
    mime_types::{GNOME_COPIED_FILES, KDE_CUT_MARKER},
};
use clipleaf_ipc::protocol::{
    handshake::{ErrorCode, ErrorReply, Hello, HelloReply},
    v1::models::{
        Added, Clear, Delete, EntrySummary, Event, EventSelection, FileOp, Kind, List, ListReply, Paste, Pin, Removed, Restore, Selection,
        SelectionChanged, Subscribe, SubscribeReply, Thumb, TypeSummary, Updated,
    },
};

use crate::{
    change_feed::{Change, ChangeFeed},
    index::{IndexMsg, Item, SnapshotHandle},
    ipc::{
        ipc_requests::{IpcRequest, IpcRequestSender},
        message_handler::{ReplyWaitHandle, RequestMessageHandler},
    },
    selection::SelectionHandle,
    storage::{Data, TypeMeta},
};

const SUPPORTED_VERSION: u32 = 1;
const SERVER_STRING: &str = concat!("clipleafd ", env!("CARGO_PKG_VERSION"));
const FEATURES: [&str; 1] = ["paste"];

pub struct HandlerV1 {
    snapshot: SnapshotHandle,
    selection: SelectionHandle,
    change_feed: Arc<ChangeFeed>,
    request_sender: IpcRequestSender,
    index_sender: Sender<IndexMsg>,
    subscription: Option<(Receiver<Change>, Arc<EventFd>)>,
    thumbs: bool,
}

impl HandlerV1 {
    pub fn new(
        snapshot: SnapshotHandle,
        selection: SelectionHandle,
        change_feed: Arc<ChangeFeed>,
        request_sender: IpcRequestSender,
        index_sender: Sender<IndexMsg>,
    ) -> Self {
        Self {
            snapshot,
            selection,
            change_feed,
            request_sender,
            index_sender,
            subscription: None,
            thumbs: false,
        }
    }
}

impl Clone for HandlerV1 {
    fn clone(&self) -> Self {
        Self::new(
            self.snapshot.clone(),
            self.selection.clone(),
            self.change_feed.clone(),
            self.request_sender.clone(),
            self.index_sender.clone(),
        )
    }
}

impl RequestMessageHandler for HandlerV1 {
    fn handle_hello(&mut self, msg: Hello) -> Result<HelloReply, ErrorReply> {
        if !msg.versions.contains(&SUPPORTED_VERSION) {
            return Err(ErrorReply {
                code: ErrorCode::UnsupportedVersion,
                message: format!("Supported versions: [{SUPPORTED_VERSION}]"),
            });
        }

        Ok(HelloReply {
            version: SUPPORTED_VERSION,
            features: msg.features.into_iter().filter(|f| FEATURES.contains(&f.as_str())).collect(),
            daemon: Some(SERVER_STRING.into()),
        })
    }

    fn list(&mut self, msg: List, reply: ReplyWaitHandle<List>) -> io::Result<()> {
        if msg.query.is_some() {
            return reply.set_reply(Err(ErrorReply {
                code: ErrorCode::Unavailable,
                message: "search not supported yet".into(),
            }));
        }

        let snapshot = self.snapshot.get_clone();

        let start = msg
            .before_seq
            .map_or(0, |before| snapshot.items.partition_point(|item| item.seq >= before));
        let after_start = &snapshot.items[start..];
        let page = &after_start[..after_start.len().min(msg.limit.unwrap_or(100).min(100) as usize)];

        reply.set_reply(Ok(ListReply {
            entries: page.iter().map(|item| build_summary(item, msg.thumbs)).collect(),
            total: snapshot.items.len() as u64,
            remaining: (after_start.len() - page.len()) as u64,
        }))
    }

    fn restore(&mut self, req: Restore, reply: ReplyWaitHandle<Restore>) -> io::Result<()> {
        if req.selection != Selection::Clipboard {
            return reply.set_reply(Err(ErrorReply {
                code: ErrorCode::BadRequest,
                message: "primary selection not supported".into(),
            }));
        }

        // The Wayland thread replies after the restore and the index Touch
        // On a send error the dropped handle replies with Error "internal".
        let kind = req.kind.map(content_kind);
        if let Err(e) = self.request_sender.send(IpcRequest::Restore { id: req.id, kind, reply }) {
            log_error!("Failed to queue restore of entry {}: {e}", req.id);
        }
        Ok(())
    }

    fn paste(&mut self, req: Paste, reply: ReplyWaitHandle<Paste>) -> io::Result<()> {
        if let Err(e) = self.request_sender.send(IpcRequest::Paste { req, reply }) {
            log_error!("Failed to queue a paste: {e}");
        }
        Ok(())
    }

    fn pin(&mut self, req: Pin, reply: ReplyWaitHandle<Pin>) -> io::Result<()> {
        if let Err(e) = self.index_sender.send(IndexMsg::Pin {
            id: req.id,
            pinned: req.pinned,
            reply,
        }) {
            log_error!("Failed to queue pin of entry {}: {e}", req.id);
        }
        Ok(())
    }

    fn delete(&mut self, req: Delete, reply: ReplyWaitHandle<Delete>) -> io::Result<()> {
        if let Err(e) = self.index_sender.send(IndexMsg::Delete { id: req.id, reply }) {
            log_error!("Failed to queue delete of entry {}: {e}", req.id);
        }
        Ok(())
    }

    fn clear(&mut self, req: Clear, reply: ReplyWaitHandle<Clear>) -> io::Result<()> {
        if let Err(e) = self.index_sender.send(IndexMsg::Clear {
            include_pinned: req.include_pinned,
            reply,
        }) {
            log_error!("Failed to queue clear: {e}");
        }
        Ok(())
    }

    fn subscribe(&mut self, msg: Subscribe, subscribe_signal: &Arc<EventFd>) -> SubscribeReply {
        self.thumbs = msg.thumbs;
        self.subscription = Some((self.change_feed.subscribe(subscribe_signal), subscribe_signal.clone()));

        let selection = self.selection.get();
        SubscribeReply {
            entries: self.snapshot.get_clone().items.len() as u64,
            clipboard_id: selection.clipboard,
            primary_id: selection.primary,
        }
    }

    fn next_event(&mut self) -> Option<Event> {
        let (changes, signal) = self.subscription.as_mut()?;
        let change = match changes.try_recv() {
            Ok(change) => change,
            Err(TryRecvError::Empty) => return None,
            // dropped by the feed for falling behind - start over with a new queue
            Err(TryRecvError::Disconnected) => {
                *changes = self.change_feed.subscribe(signal);
                return Some(Event::Cleared);
            }
        };
        Some(match change {
            Change::Added(item) => Event::Added(Added {
                entry: build_summary(&item, self.thumbs),
            }),
            Change::Updated(item) => Event::Updated(Updated {
                entry: build_summary(&item, self.thumbs),
            }),
            Change::Removed(id) => Event::Removed(Removed { id }),
            Change::Cleared => Event::Cleared,
            Change::Selection { is_primary, id } => Event::SelectionChanged(SelectionChanged {
                selection: if is_primary {
                    EventSelection::Primary
                } else {
                    EventSelection::Clipboard
                },
                id,
            }),
        })
    }
}

fn content_kind(kind: Kind) -> ContentKind {
    match kind {
        Kind::Text => ContentKind::Text,
        Kind::Html => ContentKind::Html,
        Kind::Markdown => ContentKind::Markdown,
        Kind::Image => ContentKind::Image,
        Kind::File => ContentKind::File,
        Kind::Password => ContentKind::Password,
        Kind::Other => ContentKind::Other,
    }
}

pub fn build_summary(item: &Item, include_thumb: bool) -> EntrySummary {
    let mut types = Vec::with_capacity(item.entry.types.len());
    let mut file_op = None;
    for t in &item.entry.types {
        let files_count = match t.meta {
            Some(TypeMeta::FileList { items }) => {
                file_op.get_or_insert(FileOp::Copy);
                Some(items)
            }
            _ => None,
        };

        let content_kind = ContentKind::from_mime(&t.mime);
        let preview = match content_kind {
            Some(ContentKind::Text | ContentKind::File | ContentKind::Html | ContentKind::Markdown | ContentKind::Password) => match &t.data {
                Data::Inline(buff) => buff.to_vec(),
                Data::File(payload_file) => payload_file.head().map_or_default(|head| head.to_vec()),
            },
            _ => Vec::default(),
        };

        if t.mime.mime() == KDE_CUT_MARKER {
            file_op = Some(match &t.data {
                Data::Inline(b) if b.as_ref() == b"1" => FileOp::Cut,
                _ => FileOp::Copy,
            });
        } else if t.mime.mime() == GNOME_COPIED_FILES && preview.split(|&b| b == b'\n').next() == Some(b"cut") {
            file_op = Some(FileOp::Cut);
        }

        let kind = match content_kind {
            Some(ContentKind::File) => Kind::File,
            Some(ContentKind::Html) => Kind::Html,
            Some(ContentKind::Image) => Kind::Image,
            Some(ContentKind::Markdown) => Kind::Markdown,
            // a marker kept for the restore, not content of its own: the entry shows as its other types
            Some(ContentKind::Password) => continue,
            Some(ContentKind::Text) => Kind::Text,
            Some(ContentKind::Other) => Kind::Other,
            _ => continue,
        };

        let thumb = match (content_kind, &t.meta) {
            (Some(ContentKind::Image), Some(TypeMeta::ThumbNail(Some(thumb)))) => Some(Thumb {
                data: include_thumb.then(|| thumb.jpeg.to_vec()),
                state: clipleaf_ipc::protocol::v1::models::ThumbState::Ready,
                format: Some("image/jpeg".to_string()),
                width: Some(thumb.width as u32),
                height: Some(thumb.height as u32),
                src_width: Some(thumb.src_width),
                src_height: Some(thumb.src_height),
                orientation: Some(thumb.orientation),
                has_alpha: Some(thumb.has_alpha),
            }),
            (Some(ContentKind::Image), Some(TypeMeta::ThumbNail(None))) => Some(Thumb {
                state: clipleaf_ipc::protocol::v1::models::ThumbState::Unavailable,
                format: None,
                width: None,
                height: None,
                src_width: None,
                src_height: None,
                orientation: None,
                has_alpha: None,
                data: None,
            }),
            (Some(ContentKind::Image), None) => Some(Thumb {
                state: clipleaf_ipc::protocol::v1::models::ThumbState::Pending,
                format: None,
                width: None,
                height: None,
                src_width: None,
                src_height: None,
                orientation: None,
                has_alpha: None,
                data: None,
            }),
            _ => None,
        };

        types.push(TypeSummary {
            mime: t.mime.mime().to_string(),
            size: t.size,
            file_count: files_count,
            kind,
            preview,
            thumb,
        });
    }

    EntrySummary {
        id: item.entry.id,
        seq: item.seq,
        pinned: item.pinned,
        score: None,
        time_ms: item.time_ms,
        types,
        file_op,
    }
}
