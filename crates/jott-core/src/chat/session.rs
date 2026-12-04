//! The open folder as the chat loop sees it: np's search, the guarded file reads, and the tree walk the window uses.

use super::{Found, Hit, Notes};
use crate::ipc::VaultSession;
use crate::vault::walk::EntryKind;
use std::sync::Arc;

/// A session plus the search mode the window is set to, so the model searches the way the palette does.
pub struct SessionNotes {
    pub session: Arc<VaultSession>,
    /// `hybrid`, `keyword` or `semantic`.
    pub mode: String,
}

impl Notes for SessionNotes {
    async fn search(&self, query: &str, limit: u8, rerank: bool) -> Result<Found, String> {
        let results = self.session.search_for_chat(query, limit, &self.mode, rerank).await.map_err(|e| e.message)?;
        Ok(Found {
            reranked: results.rerank.as_ref().is_some_and(|r| r.ran),
            note: results.rerank.as_ref().filter(|r| r.reason.as_deref() == Some("timeout")).and_then(|r| r.notice.clone()),
            hits: results
                .hits
                .into_iter()
                // An image hit has no text the model could read.
                .filter(|h| h.kind != "image")
                .map(|h| Hit { path: h.path, snippet: h.snippet, score: h.rerank_score.unwrap_or(h.score) })
                .collect(),
        })
    }

    fn read(&self, rel: &str) -> Result<String, String> {
        self.session.read_note(rel).map(|note| note.text).map_err(|e| e.message)
    }

    fn list(&self) -> Result<Vec<(String, bool)>, String> {
        let listing = self.session.listing().map_err(|e| e.message)?;
        Ok(listing
            .nodes
            .into_iter()
            .filter(|n| matches!(n.kind, EntryKind::Folder | EntryKind::Note | EntryKind::Generated))
            .map(|n| (n.rel, n.kind == EntryKind::Folder))
            .collect())
    }

    fn name(&self) -> String {
        let vault = self.session.vault();
        vault.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| vault.display().to_string())
    }
}
