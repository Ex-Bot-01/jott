//! The embedding server Settings → Models can point np at (np 0.10.0's `openai-compatible` provider).
//!
//! Its address, model, width and prefixes live in `embed-server.json` in Jott's data folder, never in the vault and
//! never in np's config: np reads the address and the token only from its environment, which the session sets per
//! child through [`NpEnv`]. The token lives in the credential store. The file also lists the folders the person
//! allowed to send note text to the server's host, because consent is per folder and np's config is not.

use crate::chat::{place, Allowed, ChatFailure, Place};
use crate::llm::{Endpoint, LlmClient, SecretStore, Slot};
use crate::np::client::NpEnv;
use crate::np::methods::ServerEmbedding;
use crate::sync::guarded;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const CONFIG_FILE: &str = "embed-server.json";

/// What the person set, plus the folders they allowed. Unknown keys are ignored and missing ones take their
/// defaults, so an older or newer Jott can read the file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct EmbedServerConfig {
    pub base_url: String,
    pub model: String,
    pub dim: Option<u32>,
    pub prefix_doc: String,
    pub prefix_query: String,
    pub allowed: Vec<Allowed>,
}

/// The settings the window edits: everything in [`EmbedServerConfig`] except the consent list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct EmbedServerSettings {
    pub base_url: String,
    pub model: String,
    pub dim: Option<u32>,
    pub prefix_doc: String,
    pub prefix_query: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EmbedServerStatus {
    pub settings: EmbedServerSettings,
    /// Whether a token is saved. The token itself never leaves the core.
    pub token_saved: bool,
    /// An address, a model and a width are set, so np could be pointed at the server.
    pub ready: bool,
    /// The server's host and port, and where that is, for the sentence that asks before note text leaves.
    pub host: Option<String>,
    pub place: Option<Place>,
    /// The credential store could not be asked, in its own words.
    pub secret_error: Option<String>,
}

/// np's own limit on `embeddings.dim`.
const MAX_DIM: u32 = 65_535;

pub struct EmbedServer {
    data: PathBuf,
    secrets: Arc<dyn SecretStore>,
    client: LlmClient,
    config: Mutex<EmbedServerConfig>,
}

impl EmbedServer {
    /// Reads `embed-server.json` from `data`. A file that is missing or cannot be read starts from the defaults.
    pub fn open(data: &Path, secrets: Arc<dyn SecretStore>) -> Self {
        let config = std::fs::read_to_string(data.join(CONFIG_FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { data: data.to_path_buf(), secrets, client: LlmClient::new(), config: Mutex::new(config) }
    }

    pub fn status(&self) -> EmbedServerStatus {
        let config = guarded(&self.config).clone();
        let (token_saved, secret_error) = match self.secrets.get(Slot::Embed) {
            Ok(token) => (token.is_some(), None),
            Err(e) => (false, Some(e.0)),
        };
        let host = host_of(&config.base_url);
        EmbedServerStatus {
            ready: ready(&config),
            place: host.as_deref().map(place),
            host,
            settings: settings_of(&config),
            token_saved,
            secret_error,
        }
    }

    /// Saves the settings. The address and the width are checked here, so a typo is heard about at once.
    pub fn save_settings(&self, settings: EmbedServerSettings) -> Result<EmbedServerStatus, ChatFailure> {
        if !settings.base_url.trim().is_empty() {
            Endpoint::new(&settings.base_url, "").map_err(ChatFailure::from)?;
        }
        if let Some(dim) = settings.dim {
            if dim == 0 || dim > MAX_DIM {
                return Err(failure("badWidth", format!("The width must be between 1 and {MAX_DIM}.")));
            }
        }
        if settings.model.chars().any(char::is_control) || settings.model.trim().chars().count() > 256 {
            return Err(failure("badModel", "The model name must be at most 256 characters, on one line."));
        }
        {
            let mut config = guarded(&self.config);
            config.base_url = settings.base_url.trim().trim_end_matches('/').to_string();
            config.model = settings.model.trim().to_string();
            config.dim = settings.dim;
            config.prefix_doc = settings.prefix_doc;
            config.prefix_query = settings.prefix_query;
            self.persist(&config)?;
        }
        Ok(self.status())
    }

    /// Saves the token, or removes it when `token` is `None` or blank.
    pub fn set_token(&self, token: Option<&str>) -> Result<EmbedServerStatus, ChatFailure> {
        let result = match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(token) => self.secrets.set(Slot::Embed, token),
            None => self.secrets.remove(Slot::Embed),
        };
        result.map_err(|e| failure("secret", e.to_string()))?;
        Ok(self.status())
    }

    /// Tries an address before it is saved, and answers the width of its vectors. `token: None` uses the saved
    /// token. Only the fixed word `test` is sent.
    pub async fn test(&self, base: &str, model: &str, token: Option<&str>) -> Result<u32, ChatFailure> {
        let endpoint = Endpoint::new(base, model)?;
        let saved = match token {
            Some(_) => None,
            None => self.secrets.get(Slot::Embed).map_err(|e| failure("secret", e.to_string()))?,
        };
        let token = token.or(saved.as_deref());
        let width = self.client.embedding_width(&endpoint, token).await?;
        u32::try_from(width)
            .ok()
            .filter(|w| *w <= MAX_DIM)
            .ok_or_else(|| failure("badWidth", format!("The server answered vectors {width} wide, more than np takes.")))
    }

    /// What np should be told to embed with, once the settings are complete.
    pub fn np_settings(&self) -> Option<ServerEmbedding> {
        let config = guarded(&self.config);
        ready(&config).then(|| ServerEmbedding {
            model: config.model.clone(),
            dim: config.dim.unwrap_or_default(),
            prefix_doc: config.prefix_doc.clone(),
            prefix_query: config.prefix_query.clone(),
        })
    }

    /// The server's host and port, when an address is set.
    pub fn host(&self) -> Option<String> {
        host_of(&guarded(&self.config).base_url)
    }

    /// Whether note text from `vault` may go to the server's host.
    pub fn allowed(&self, vault: &Path) -> bool {
        let config = guarded(&self.config);
        let Some(host) = host_of(&config.base_url) else { return false };
        let vault = vault.display().to_string();
        config.allowed.iter().any(|a| a.vault == vault && a.host == host)
    }

    /// Remembers that note text from `vault` may go to the server's host.
    pub fn allow(&self, vault: &Path) -> Result<(), ChatFailure> {
        let mut config = guarded(&self.config);
        let Some(host) = host_of(&config.base_url) else {
            return Err(failure("notReady", "Set the server's address first."));
        };
        let entry = Allowed { vault: vault.display().to_string(), host };
        if !config.allowed.contains(&entry) {
            config.allowed.push(entry);
        }
        self.persist(&config)
    }

    /// What every np started for `vault` is told: the address and the token when the settings are complete and the
    /// folder is allowed, nothing otherwise.
    pub fn env_for(&self, vault: &Path) -> NpEnv {
        if !self.allowed(vault) || self.np_settings().is_none() {
            return NpEnv::default();
        }
        let base = guarded(&self.config).base_url.clone();
        NpEnv { embed_base_url: Some(base), embed_api_key: self.secrets.get(Slot::Embed).ok().flatten() }
    }

    fn persist(&self, config: &EmbedServerConfig) -> Result<(), ChatFailure> {
        let text = serde_json::to_string_pretty(config).expect("the embedding server settings always serialise");
        crate::history::write_private(&self.data.join(CONFIG_FILE), &text)
            .map_err(|e| failure("io", format!("The embedding server settings could not be saved ({e}).")))
    }
}

fn failure(kind: &'static str, message: impl Into<String>) -> ChatFailure {
    ChatFailure { kind, message: message.into(), hosts: Vec::new() }
}

fn ready(config: &EmbedServerConfig) -> bool {
    !config.base_url.is_empty() && !config.model.is_empty() && config.dim.is_some()
}

fn host_of(base: &str) -> Option<String> {
    Endpoint::new(base, "").ok().map(|e| e.host().to_string())
}

fn settings_of(config: &EmbedServerConfig) -> EmbedServerSettings {
    EmbedServerSettings {
        base_url: config.base_url.clone(),
        model: config.model.clone(),
        dim: config.dim,
        prefix_doc: config.prefix_doc.clone(),
        prefix_query: config.prefix_query.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::MemorySecrets;

    fn server(dir: &Path) -> EmbedServer {
        EmbedServer::open(dir, Arc::new(MemorySecrets::default()))
    }

    fn settings(base: &str, dim: Option<u32>) -> EmbedServerSettings {
        EmbedServerSettings { base_url: base.into(), model: "qwen3-embedding".into(), dim, ..Default::default() }
    }

    #[test]
    fn settings_survive_a_restart_and_a_bad_width_or_address_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let s = server(dir.path());
        let saved = s.save_settings(settings(" http://box.lan:8080/v1/ ", Some(1024))).unwrap();
        assert!(saved.ready);
        assert_eq!(saved.host.as_deref(), Some("box.lan:8080"));
        assert_eq!(saved.place, Some(Place::Network));
        assert_eq!(server(dir.path()).status().settings.base_url, "http://box.lan:8080/v1");
        assert_eq!(s.save_settings(settings("box.lan", Some(8))).unwrap_err().kind, "badAddress");
        assert_eq!(s.save_settings(settings("http://box", Some(0))).unwrap_err().kind, "badWidth");
        assert!(!s.save_settings(settings("http://box", None)).unwrap().ready, "no width, not ready");
    }

    #[test]
    fn a_folder_gets_the_address_and_token_only_once_it_is_allowed_for_that_host() {
        let dir = tempfile::tempdir().unwrap();
        let s = server(dir.path());
        s.save_settings(settings("http://box.lan:8080/v1", Some(1024))).unwrap();
        s.set_token(Some("t0ken")).unwrap();
        let vault = Path::new("/notes/work");
        assert_eq!(s.env_for(vault), NpEnv::default());
        s.allow(vault).unwrap();
        let env = s.env_for(vault);
        assert_eq!(env.embed_base_url.as_deref(), Some("http://box.lan:8080/v1"));
        assert_eq!(env.embed_api_key.as_deref(), Some("t0ken"));
        assert!(!format!("{env:?}").contains("t0ken"), "the key never prints");
        assert_eq!(s.env_for(Path::new("/notes/private")), NpEnv::default(), "another folder was not asked");
        s.save_settings(settings("http://other.example.com/v1", Some(1024))).unwrap();
        assert_eq!(s.env_for(vault), NpEnv::default(), "allowing one host is not allowing another");
    }
}
