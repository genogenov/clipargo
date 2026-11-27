use clipleaf_ipc::{protocol::v1::models::EntrySummary, search::search_text};

/// A history entry as the GUI holds it: the summary and the folded text it is searched by.
pub struct HistoryItem {
    pub summary: EntrySummary,
    #[allow(dead_code)]
    pub search: Box<str>,
}

impl HistoryItem {
    /// Folds the entry's text. Runs on the daemon-client thread, never on the GTK one.
    pub fn with_search_text(summary: EntrySummary) -> Self {
        Self {
            search: search_text(&summary),
            summary,
        }
    }
}
