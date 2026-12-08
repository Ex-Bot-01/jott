//! The open folder as the chat loop sees it: np's search, the guarded file reads, and the tree walk the window uses.

use super::{Found, Hit, Notes, TaskFilter};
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

    fn changed(&self) -> Result<Vec<(String, i64)>, String> {
        let listing = self.session.listing().map_err(|e| e.message)?;
        Ok(listing
            .nodes
            .into_iter()
            .filter(|n| n.kind == EntryKind::Note)
            .filter_map(|n| n.mtime_ms.map(|ms| (n.rel, ms as i64)))
            .collect())
    }

    async fn index_status(&self) -> Result<serde_json::Value, String> {
        self.session.index_facts().await.map_err(|e| e.message)
    }

    async fn open_tasks(&self, filter: TaskFilter) -> Result<serde_json::Value, String> {
        let query = crate::ipc::ItemsQuery {
            state: vec!["open".to_string()],
            since: filter.since,
            until: filter.until,
            prefix: filter.folder.map(|f| f.trim_matches('/').to_string()).filter(|f| !f.is_empty()),
            limit: filter.limit.map(u64::from),
            ..crate::ipc::ItemsQuery::default()
        };
        let answer = self.session.items(query).await.map_err(|e| e.message)?;
        if !answer.indexed {
            return Err("np has not indexed this folder yet, so it knows no tasks".to_string());
        }
        let tasks: Vec<serde_json::Value> = answer
            .items
            .iter()
            .map(|t| serde_json::json!({ "path": t.path, "line": t.line, "text": t.text, "date": t.date }))
            .collect();
        let mut result = serde_json::json!({ "tasks": tasks, "total": answer.total });
        if answer.truncated {
            result["more"] = serde_json::json!(true);
        }
        Ok(result)
    }

    fn name(&self) -> String {
        let vault = self.session.vault();
        vault.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| vault.display().to_string())
    }

    fn exists(&self, rel: &str) -> Result<bool, String> {
        self.session.entry_exists(rel).map_err(|e| e.message)
    }

    fn write(&self, rel: &str, text: &str) -> Result<(), String> {
        self.session.save_note(rel, text).map(|_| ()).map_err(|e| e.message)
    }
}
