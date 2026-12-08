//! One token for every endpoint, or one per endpoint: the person's choice in Settings → Endpoints.
//!
//! [`Tokens`] wraps the credential store and is handed to everything that reads a token, so the chat, the ranking
//! server and the embedding server never need to know which way it was set. The choice itself is kept in
//! `endpoints.json` in Jott's data folder; the tokens stay in the credential store.

use super::secret::{SecretError, SecretStore, Slot};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const CONFIG_FILE: &str = "endpoints.json";

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
struct TokensConfig {
    shared_token: bool,
}

/// What the window shows about the token choice. The token itself never leaves the core.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokensStatus {
    /// One token is used for every endpoint.
    pub shared: bool,
    /// The shared token is saved.
    pub shared_saved: bool,
    /// The credential store could not be asked, in its own words.
    pub secret_error: Option<String>,
}

pub struct Tokens {
    data: PathBuf,
    inner: Arc<dyn SecretStore>,
    shared: AtomicBool,
}

impl Tokens {
    /// Reads `endpoints.json` from `data`. A file that is missing or cannot be read means one token per endpoint.
    pub fn open(data: &Path, inner: Arc<dyn SecretStore>) -> Self {
        let config: TokensConfig = std::fs::read_to_string(data.join(CONFIG_FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { data: data.to_path_buf(), inner, shared: AtomicBool::new(config.shared_token) }
    }

    pub fn shared(&self) -> bool {
        self.shared.load(Ordering::SeqCst)
    }

    /// Switches between one token for everything and one per endpoint. No token is copied or removed: switching back
    /// finds each endpoint's own token where it was.
    pub fn set_shared(&self, on: bool) -> Result<TokensStatus, SecretError> {
        let text = serde_json::to_string_pretty(&TokensConfig { shared_token: on }).expect("the token choice always serialises");
        crate::history::write_private(&self.data.join(CONFIG_FILE), &text)
            .map_err(|e| SecretError(format!("the endpoint settings could not be saved ({e})")))?;
        self.shared.store(on, Ordering::SeqCst);
        Ok(self.status())
    }

    pub fn status(&self) -> TokensStatus {
        let (shared_saved, secret_error) = match self.inner.get(Slot::Shared) {
            Ok(token) => (token.is_some(), None),
            Err(e) => (false, Some(e.0)),
        };
        TokensStatus { shared: self.shared(), shared_saved, secret_error }
    }

    /// The slot a request for `slot` really reads and writes.
    fn route(&self, slot: Slot) -> Slot {
        if self.shared() {
            Slot::Shared
        } else {
            slot
        }
    }
}

impl SecretStore for Tokens {
    fn get(&self, slot: Slot) -> Result<Option<String>, SecretError> {
        self.inner.get(self.route(slot))
    }
    fn set(&self, slot: Slot, token: &str) -> Result<(), SecretError> {
        self.inner.set(self.route(slot), token)
    }
    fn remove(&self, slot: Slot) -> Result<(), SecretError> {
        self.inner.remove(self.route(slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::MemorySecrets;

    #[test]
    fn one_shared_token_answers_for_every_endpoint_and_switching_back_finds_each_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemorySecrets::default());
        store.set(Slot::Chat, "chat-only").unwrap();
        let tokens = Tokens::open(dir.path(), store.clone());
        assert_eq!(tokens.get(Slot::Embed).unwrap(), None);

        tokens.set_shared(true).unwrap();
        tokens.set(Slot::Shared, "one-for-all").unwrap();
        for slot in [Slot::Chat, Slot::Rerank, Slot::Embed] {
            assert_eq!(tokens.get(slot).unwrap().as_deref(), Some("one-for-all"), "{slot:?}");
        }
        assert!(tokens.status().shared_saved);
        assert!(Tokens::open(dir.path(), store.clone()).shared(), "the choice survives a restart");
        let file = std::fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap();
        assert!(!file.contains("one-for-all"), "the token stays in the credential store");

        tokens.set_shared(false).unwrap();
        assert_eq!(tokens.get(Slot::Chat).unwrap().as_deref(), Some("chat-only"));
        assert_eq!(tokens.get(Slot::Embed).unwrap(), None);
    }
}
