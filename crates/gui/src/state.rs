use std::rc::Rc;

use crate::{daemon_client::ClientEvent, history_item::HistoryItem, ui::main_window::MainWindow};

// TODO: replace with the full history model in the list view
const SHOWN: usize = 100;

#[derive(PartialEq, Eq)]
pub enum ConnState {
    Connecting,
    Connected { daemon: Option<String> },
    Disconnected,
}
pub struct AppState {
    pub conn: ConnState,
    pub con_id: u64,
    // newest first by seq
    pub history: Vec<HistoryItem>,
    pub clipboard_id: Option<u64>,
}
impl AppState {
    pub fn apply(&mut self, u: ClientEvent, main: &Rc<MainWindow>) -> bool {
        match u {
            ClientEvent::Connected { connection_id, daemon } => {
                if let ConnState::Connected { daemon: prev_daemon } = &self.conn
                    && prev_daemon == &daemon
                    && self.con_id == connection_id
                {
                    return false; // no change
                }
                self.conn = ConnState::Connected { daemon };
                self.con_id = connection_id;
                main.set_status(&self.status_text(), true);
                true
            }
            ClientEvent::Disconnected => {
                if let ConnState::Disconnected = self.conn {
                    return false; // no change
                }
                self.conn = ConnState::Disconnected;
                main.set_status(&self.status_text(), false);
                true
            }
            ClientEvent::Reset { connection_id, clipboard_id } if connection_id == self.con_id => {
                self.history.clear();
                self.clipboard_id = clipboard_id;
                self.show_history(main);
                true
            }
            ClientEvent::Page { connection_id, items } if connection_id == self.con_id => {
                let shown = self.history.len() < SHOWN;
                self.history.extend(items);
                if shown {
                    self.show_history(main);
                }
                true
            }
            ClientEvent::Added { connection_id, item } | ClientEvent::Updated { connection_id, item } if connection_id == self.con_id => {
                self.remove(item.summary.id);
                let pos = self.history.partition_point(|it| it.summary.seq > item.summary.seq);
                self.history.insert(pos, item);
                self.show_history(main);
                true
            }
            ClientEvent::Removed { connection_id, id } if connection_id == self.con_id => {
                self.remove(id);
                self.show_history(main);
                true
            }
            ClientEvent::ClipboardChanged { connection_id, id } if connection_id == self.con_id => {
                self.clipboard_id = id;
                true
            }
            ClientEvent::Reset { .. }
            | ClientEvent::Page { .. }
            | ClientEvent::Added { .. }
            | ClientEvent::Updated { .. }
            | ClientEvent::Removed { .. }
            | ClientEvent::ClipboardChanged { .. } => false,
            ClientEvent::Restored { is_successful } => {
                main.on_restored(is_successful);
                true
            }
        }
    }
    fn remove(&mut self, id: u64) {
        if let Some(pos) = self.history.iter().position(|it| it.summary.id == id) {
            self.history.remove(pos);
        }
    }

    fn show_history(&self, main: &MainWindow) {
        main.set_list(self.history.iter().take(SHOWN).cloned().collect(), self.history.len() as u64);
    }

    pub fn status_text(&self) -> String {
        match &self.conn {
            ConnState::Connecting => "Connecting to daemon…".to_string(),
            ConnState::Connected { daemon } => {
                if let Some(d) = daemon {
                    format!("Connected to daemon: {d}")
                } else {
                    "Connected to daemon".to_string()
                }
            }
            ConnState::Disconnected => "Disconnected from daemon".to_string(),
        }
    }
}
