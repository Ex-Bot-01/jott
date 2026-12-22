//! Everything the window asks of the chat: its settings, its tokens, the per-folder question about where note text
//! goes, the conversation, and Stop.
//!
//! The settings live in `chat.json` in Jott's data folder, never in the vault. The tokens live in the credential
//! store. A conversation belongs to one folder and is not saved; opening another folder starts a new one.

use super::local::LocalTime;
use super::{run_turn_with, Approvals, ChatEvent, ChatSettings, Notes, Remote, SessionNotes, WritePolicy};
use crate::ipc::VaultSession;
use crate::llm::{Endpoint, LlmClient, LlmError, Message, SecretStore, Slot};
use crate::sync::guarded;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const CONFIG_FILE: &str = "chat.json";

/// The most tool rounds a person may allow one answer.
const MAX_ROUNDS_LIMIT: u8 = 60;

/// What the person set. Unknown keys in the file are ignored and missing ones take their defaults, so an older or
/// newer Jott can read it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatConfig {
    pub base_url: String,
    pub model: String,
    pub use_tools: bool,
    pub notes_per_search: u8,
    pub rerank_base_url: String,
    pub rerank_model: String,
    /// How many times the model may call tools before it has to answer.
    pub max_rounds: u8,
    /// Whether the model may change notes, and whether the person is asked first.
    pub writes: WritePolicy,
    /// Folders and hosts the person allowed note text to go to.
    pub allowed: Vec<Allowed>,
}

impl Default for ChatConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            model: String::new(),
            use_tools: true,
            notes_per_search: ChatSettings::default().notes_per_search,
            rerank_base_url: String::new(),
            rerank_model: String::new(),
            max_rounds: ChatSettings::default().max_rounds,
            writes: WritePolicy::Ask,
            allowed: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Allowed {
    pub vault: String,
    pub host: String,
}

/// The settings the window edits: everything in [`ChatConfig`] except the consent list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatSettingsDto {
    pub base_url: String,
    pub model: String,
    pub use_tools: bool,
    pub notes_per_search: u8,
    pub rerank_base_url: String,
    pub rerank_model: String,
    pub max_rounds: u8,
    pub writes: WritePolicy,
}

impl Default for ChatSettingsDto {
    fn default() -> Self {
        dto(&ChatConfig::default())
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatStatus {
    pub settings: ChatSettingsDto,
    /// Whether a token is saved. The token itself never leaves the core.
    pub chat_token_saved: bool,
    pub rerank_token_saved: bool,
    /// An address and a model are set, so a message can be sent.
    pub ready: bool,
    /// The chat server's host and where it is, for the sentences that say where note text goes.
    pub host: Option<String>,
    pub place: Option<Place>,
    pub rerank_host: Option<String>,
    pub rerank_place: Option<Place>,
    /// The credential store could not be asked, in its own words.
    pub secret_error: Option<String>,
}

/// Where a host is, for the sentence that asks before note text leaves.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    ThisComputer,
    Network,
    Internet,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostAsk {
    pub host: String,
    pub place: Place,
    /// `chat` or `rerank`: which server it is.
    pub role: &'static str,
}

/// Why a chat call did not happen, in a shape the window branches on.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatFailure {
    pub kind: &'static str,
    pub message: String,
    /// For `consentNeeded`: the hosts still to be allowed for this folder.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<HostAsk>,
}

impl ChatFailure {
    fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), hosts: Vec::new() }
    }
}

impl From<LlmError> for ChatFailure {
    fn from(e: LlmError) -> Self {
        let kind = match &e {
            LlmError::BadAddress => "badAddress",
            LlmError::Unreachable(_) => "unreachable",
            LlmError::Unauthorized => "unauthorized",
            LlmError::NotFound(_) => "notFound",
            LlmError::ToolsRefused(_) => "toolsRefused",
            LlmError::Refused { .. } => "refused",
            LlmError::Malformed(_) => "malformed",
            LlmError::Cut => "cut",
        };
        ChatFailure::new(kind, e.to_string())
    }
}

/// One finished turn, as the window reads it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TurnDto {
    pub text: String,
    pub used: Vec<String>,
    /// Notes the model created or changed.
    pub changed: Vec<String>,
    pub tools_refused: bool,
}

/// A note converted to the Open Knowledge Format, waiting for the person to look at it before it replaces anything.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OkfDraft {
    pub text: String,
    /// The model that wrote it.
    pub model: String,
    /// The server stopped the answer because it ran out of room, so the end of the note may be missing.
    pub cut: bool,
    /// What [`okf::check`](super::okf::check) found: errors block accepting the draft until the person fixes them.
    pub check: super::okf::Check,
    /// Target OKF bundle folder (for example `"knowledge"`).
    #[serde(default)]
    pub suggested_bundle: String,
    /// Suggested concept path inside `suggested_bundle` (for example `"meetings/call-with-anna.md"`).
    #[serde(default)]
    pub suggested_path: String,
    /// True when `suggested_path` names an existing concept in `suggested_bundle` other than the source note.
    #[serde(default)]
    pub merges_existing: bool,
}

#[derive(Default)]
struct Conversation {
    vault: Option<PathBuf>,
    history: Vec<Message>,
    /// The server refused tools earlier in this conversation, so they are not offered again.
    tools_refused: bool,
    /// Bumped by every reset, so a turn that finishes after one does not write into the new conversation.
    generation: u64,
}

/// What a turn needs to know about where it runs: whether np can rerank and keep tasks here, and the person's clock.
#[derive(Debug, Clone, Default)]
pub struct Here {
    pub local_rerank: bool,
    pub tasks: bool,
    pub clock: LocalTime,
}

/// The changes waiting for the person's answer, shared by the service (which hears the answers) and the running turn
/// (which waits for them).
#[derive(Clone, Default)]
struct PendingApprovals {
    waiting: Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<bool>>>>,
    next: Arc<AtomicU64>,
    /// "Allow all changes in this chat" was pressed.
    all: Arc<AtomicBool>,
}

impl PendingApprovals {
    /// Drops every unanswered question, which answers each one with no.
    fn clear(&self) {
        guarded(&self.waiting).clear();
    }
}

impl Approvals for PendingApprovals {
    fn ask(&self) -> (u64, Pin<Box<dyn Future<Output = bool> + Send>>) {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = tokio::sync::oneshot::channel();
        guarded(&self.waiting).insert(id, tx);
        (id, Box::pin(async move { rx.await.unwrap_or(false) }))
    }

    fn allow_all(&self) -> bool {
        self.all.load(Ordering::SeqCst)
    }
}

pub struct ChatService {
    data: PathBuf,
    secrets: Arc<dyn SecretStore>,
    client: LlmClient,
    config: Mutex<ChatConfig>,
    conversation: Mutex<Conversation>,
    running: Mutex<Option<tokio::task::AbortHandle>>,
    approvals: PendingApprovals,
    converting: Mutex<Option<tokio::task::AbortHandle>>,
}

impl ChatService {
    /// Reads `chat.json` from `data`. A file that is missing or cannot be read starts from the defaults.
    pub fn open(data: &Path, secrets: Arc<dyn SecretStore>) -> Self {
        let config = std::fs::read_to_string(data.join(CONFIG_FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            data: data.to_path_buf(),
            secrets,
            client: LlmClient::new(),
            config: Mutex::new(config),
            conversation: Mutex::new(Conversation::default()),
            running: Mutex::new(None),
            approvals: PendingApprovals::default(),
            converting: Mutex::new(None),
        }
    }

    pub fn status(&self) -> ChatStatus {
        let config = guarded(&self.config).clone();
        let mut secret_error = None;
        let mut saved = |slot| match self.secrets.get(slot) {
            Ok(token) => token.is_some(),
            Err(e) => {
                secret_error = Some(e.0);
                false
            }
        };
        let chat_token_saved = saved(Slot::Chat);
        let rerank_token_saved = saved(Slot::Rerank);
        let host = |base: &str| Endpoint::new(base, "").ok().map(|e| e.host().to_string());
        let (chat_host, rerank_host) = (host(&config.base_url), host(&config.rerank_base_url));
        ChatStatus {
            ready: !config.base_url.is_empty() && !config.model.is_empty(),
            settings: dto(&config),
            chat_token_saved,
            rerank_token_saved,
            place: chat_host.as_deref().map(place),
            host: chat_host,
            rerank_place: rerank_host.as_deref().map(place),
            rerank_host,
            secret_error,
        }
    }

    /// Saves the settings. Addresses are checked here, so the window hears about a typo when it saves rather than
    /// when it first sends.
    pub fn save_settings(&self, settings: ChatSettingsDto) -> Result<ChatStatus, ChatFailure> {
        for base in [&settings.base_url, &settings.rerank_base_url] {
            if !base.trim().is_empty() {
                Endpoint::new(base, "").map_err(ChatFailure::from)?;
            }
        }
        {
            let mut config = guarded(&self.config);
            config.base_url = settings.base_url.trim().trim_end_matches('/').to_string();
            config.model = settings.model.trim().to_string();
            config.use_tools = settings.use_tools;
            config.notes_per_search = settings.notes_per_search.clamp(1, 20);
            config.rerank_base_url = settings.rerank_base_url.trim().trim_end_matches('/').to_string();
            config.rerank_model = settings.rerank_model.trim().to_string();
            config.max_rounds = settings.max_rounds.clamp(1, MAX_ROUNDS_LIMIT);
            config.writes = settings.writes;
            self.persist(&config)?;
        }
        // Different tools may be on offer now, so a refusal remembered from the old server no longer holds.
        guarded(&self.conversation).tools_refused = false;
        Ok(self.status())
    }

    /// Saves a token, or removes it when `token` is `None` or blank.
    pub fn set_token(&self, slot: Slot, token: Option<&str>) -> Result<ChatStatus, ChatFailure> {
        let result = match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(token) => self.secrets.set(slot, token),
            None => self.secrets.remove(slot),
        };
        result.map_err(|e| ChatFailure::new("secret", e.to_string()))?;
        Ok(self.status())
    }

    /// Tries an address before it is saved. `token: None` uses the saved token. The chat server is asked for its
    /// models; a rerank server is asked to rank one short document, since many of them list no models.
    pub async fn test(&self, slot: Slot, base: &str, model: &str, token: Option<&str>) -> Result<Vec<String>, ChatFailure> {
        let endpoint = Endpoint::new(base, model)?;
        let saved;
        let token = match token {
            Some(t) => Some(t),
            None => {
                saved = self.secrets.get(slot).map_err(|e| ChatFailure::new("secret", e.to_string()))?;
                saved.as_deref()
            }
        };
        match slot {
            Slot::Chat | Slot::Shared => Ok(self.client.models(&endpoint, token).await?),
            Slot::Rerank => {
                self.client.rerank(&endpoint, token, "test", &["test".to_string()]).await?;
                Ok(Vec::new())
            }
            Slot::Embed => {
                self.client.embedding_width(&endpoint, token).await?;
                Ok(Vec::new())
            }
        }
    }

    /// The servers that would receive note text from this folder and have not been allowed for it yet.
    pub fn hosts_to_allow(&self, vault: &Path) -> Vec<HostAsk> {
        let config = guarded(&self.config).clone();
        let vault = vault.display().to_string();
        servers(&config)
            .into_iter()
            .filter(|ask| !config.allowed.iter().any(|a| a.vault == vault && a.host == ask.host))
            .collect()
    }

    /// Remembers that note text from `vault` may go to these hosts.
    pub fn allow(&self, vault: &Path, hosts: &[String]) -> Result<(), ChatFailure> {
        let mut config = guarded(&self.config);
        let vault = vault.display().to_string();
        for host in hosts {
            let entry = Allowed { vault: vault.clone(), host: host.clone() };
            if !config.allowed.contains(&entry) {
                config.allowed.push(entry);
            }
        }
        self.persist(&config)
    }

    /// Asks the model about the notes in the open folder. `clock` is the person's, as the window reports it.
    pub async fn send(
        &self,
        session: Arc<VaultSession>,
        mode: String,
        question: String,
        clock: LocalTime,
        emit: impl FnMut(ChatEvent) + Send + 'static,
    ) -> Result<TurnDto, ChatFailure> {
        let vault = session.vault().to_path_buf();
        let status = session.reranker_status().await;
        let here = Here {
            local_rerank: status.supported && status.present == Some(true),
            tasks: session.keeps_tasks(),
            clock,
        };
        self.send_with(SessionNotes { session, mode }, &vault, here, question, emit).await
    }

    /// [`send`](Self::send) for any [`Notes`], so it can be tested without np.
    pub async fn send_with<N: Notes + 'static>(
        &self,
        notes: N,
        vault: &Path,
        here: Here,
        question: String,
        mut emit: impl FnMut(ChatEvent) + Send + 'static,
    ) -> Result<TurnDto, ChatFailure> {
        let config = guarded(&self.config).clone();
        if config.base_url.is_empty() || config.model.is_empty() {
            return Err(ChatFailure::new("notConfigured", "Set the chat server's address and model in Settings first."));
        }
        let hosts = self.hosts_to_allow(vault);
        if !hosts.is_empty() {
            let mut failure = ChatFailure::new("consentNeeded", "Allow note text from this folder to go to the chat server first.");
            failure.hosts = hosts;
            return Err(failure);
        }
        let remote = self.remote(&config)?;

        let (mut history, tools_refused, generation) = {
            let mut conversation = guarded(&self.conversation);
            if conversation.vault.as_deref() != Some(vault) {
                *conversation = Conversation { vault: Some(vault.to_path_buf()), generation: conversation.generation + 1, ..Conversation::default() };
                // "Allow all changes" was said about the other folder's conversation.
                self.approvals.all.store(false, Ordering::SeqCst);
            }
            (conversation.history.clone(), conversation.tools_refused, conversation.generation)
        };
        let settings = ChatSettings {
            notes_per_search: config.notes_per_search,
            max_rounds: config.max_rounds.clamp(1, MAX_ROUNDS_LIMIT),
            local_rerank: here.local_rerank,
            use_tools: config.use_tools && !tools_refused,
            local_time: here.clock,
            tasks: here.tasks,
            writes: config.writes,
            ..ChatSettings::default()
        };

        let task = {
            let mut running = guarded(&self.running);
            if running.as_ref().is_some_and(|r| !r.is_finished()) {
                return Err(ChatFailure::new("busy", "An answer is still being written."));
            }
            let approvals = self.approvals.clone();
            let task = tokio::spawn(async move {
                let outcome = run_turn_with(&notes, &remote, &settings, &mut history, &question, &approvals, &mut emit).await;
                outcome.map(|o| (o, history))
            });
            *running = Some(task.abort_handle());
            task
        };
        let joined = task.await;
        guarded(&self.running).take();
        self.approvals.clear();
        let (outcome, history) = match joined {
            Err(e) if e.is_cancelled() => return Err(ChatFailure::new("stopped", "Stopped.")),
            Err(e) => return Err(ChatFailure::new("failed", format!("The chat stopped unexpectedly ({e})."))),
            Ok(result) => result?,
        };
        let mut conversation = guarded(&self.conversation);
        if conversation.generation == generation {
            conversation.history = history;
            conversation.tools_refused |= outcome.tools_refused;
        }
        Ok(TurnDto { text: outcome.text, used: outcome.used, changed: outcome.changed, tools_refused: outcome.tools_refused })
    }

    /// The person's answer to a change the model wants to make. `all` allows every further change in this
    /// conversation. Answers whether the question was still waiting.
    pub fn approve(&self, id: u64, allow: bool, all: bool) -> bool {
        if allow && all {
            self.approvals.all.store(true, Ordering::SeqCst);
        }
        match guarded(&self.approvals.waiting).remove(&id) {
            Some(answer) => answer.send(allow).is_ok(),
            None => false,
        }
    }

    /// Stops the answer being written, if there is one. The question it was answering is not kept.
    pub fn stop(&self) -> bool {
        self.approvals.clear();
        match guarded(&self.running).take() {
            Some(handle) => {
                handle.abort();
                true
            }
            None => false,
        }
    }

    /// Starts a new conversation.
    pub fn reset(&self) {
        self.stop();
        self.approvals.all.store(false, Ordering::SeqCst);
        let mut conversation = guarded(&self.conversation);
        let generation = conversation.generation + 1;
        *conversation = Conversation { generation, ..Conversation::default() };
    }

    /// Asks the chat model to rewrite one note as an Open Knowledge Format concept. Nothing is written: the window
    /// shows the draft and the person decides. The window asks before the note is sent, naming the host. `files` is
    /// every file in the folder, so the note's `[[wikilinks]]` can be resolved.
    pub async fn convert_okf(&self, rel: &str, text: &str, files: &[String], now_ms: i64) -> Result<OkfDraft, ChatFailure> {
        let messages = vec![
            Message::system(super::okf::system_prompt()),
            Message::user(super::okf::user_message(rel, text)),
        ];
        let (mut replies, model) = self.ask_once(vec![messages], "A note is already being converted.").await?;
        let reply = replies.remove(0);
        let at = super::local::rfc3339_utc(now_ms);
        let converted = super::okf::finish(&reply.text, text, &model, &at, super::okf::Within { rel, files })
            .map_err(|why| ChatFailure::new("malformed", why))?;
        let kind = super::okf_fields::fields(&converted, now_ms).kind;
        let suggested_path = super::okf::sanitize_concept_subpath(
            rel.rsplit(['/', '\\']).next().unwrap_or(rel),
            kind.as_deref(),
        )
        .unwrap_or_else(|| "notes/note.md".to_string());
        Ok(OkfDraft {
            check: super::okf::check(&converted),
            text: converted,
            model,
            cut: reply.finish_reason.as_deref() == Some("length"),
            suggested_bundle: crate::okf::cluster::DEFAULT_BUNDLE.to_string(),
            suggested_path,
            merges_existing: false,
        })
    }

    /// Rewrites one note as an OKF concept and proposes where it belongs inside `route.bundle` (either a clustered
    /// subfolder path or an existing concept to merge into).
    pub async fn convert_okf_routed(
        &self,
        rel: &str,
        text: &str,
        files: &[String],
        route: &super::okf::RouteContext,
        existing_concepts: &std::collections::HashMap<String, String>,
        now_ms: i64,
    ) -> Result<OkfDraft, ChatFailure> {
        let messages = vec![
            Message::system(super::okf::routed_system_prompt()),
            Message::user(super::okf::routed_user_message(rel, text, route)),
        ];
        let (mut replies, model) = self.ask_once(vec![messages], "A note is already being converted.").await?;
        let reply = replies.remove(0);
        let at = super::local::rfc3339_utc(now_ms);
        let routed = super::okf::routed_finish(
            &reply.text,
            text,
            &model,
            &at,
            rel,
            &route.bundle,
            existing_concepts,
            files,
        )
        .map_err(|why| ChatFailure::new("malformed", why))?;
        Ok(OkfDraft {
            check: super::okf::check(&routed.text),
            text: routed.text,
            model,
            cut: reply.finish_reason.as_deref() == Some("length"),
            suggested_bundle: route.bundle.clone(),
            suggested_path: routed.suggested_path,
            merges_existing: routed.merges_existing,
        })
    }

    /// Asks the chat model to cluster and convert loose vault notes into concepts inside an OKF bundle.
    pub async fn propose_okf_cluster(
        &self,
        prepared: &crate::okf::cluster::PreparedCluster,
        now_ms: i64,
    ) -> Result<crate::okf::cluster::ClusterProposal, ChatFailure> {
        let conversations = prepared
            .batches
            .iter()
            .map(|batch| crate::okf::cluster::cluster_messages(prepared, batch))
            .collect();
        let (replies, model) = self.ask_once(conversations, "The model is already working on a note.").await?;
        let at = super::local::rfc3339_utc(now_ms);
        Ok(crate::okf::cluster::finish_cluster_proposal(prepared, &replies, &model, &at))
    }

    /// Asks the chat model for a note's OKF fields (type, title, description, tags) and nothing else: the note is not
    /// rewritten, and the person sees every value in the form before anything is written. `types` are the types the
    /// folder already uses, so the model can reuse one.
    pub async fn suggest_okf_fields(&self, rel: &str, text: &str, types: &[String]) -> Result<super::okf::Suggestion, ChatFailure> {
        let messages = vec![
            Message::system(super::okf::suggest_prompt(types)),
            Message::user(super::okf::suggest_message(rel, text)),
        ];
        let (replies, _) = self.ask_once(vec![messages], "The model is already working on a note.").await?;
        super::okf::parse_suggestion(&replies[0].text).map_err(|why| ChatFailure::new("malformed", why))
    }

    /// Asks the chat model to propose OKF concepts from documents read for import, one request per part of each
    /// document. Nothing is written: the window shows the proposal and the person decides.
    pub async fn propose_okf_import(
        &self,
        request: &crate::okf::import::Request,
        now_ms: i64,
    ) -> Result<crate::okf::import::Proposal, ChatFailure> {
        let parts = crate::okf::import::parts(request);
        let conversations = parts.iter().map(|part| crate::okf::import::messages(request, part)).collect();
        let (replies, model) = self.ask_once(conversations, "The model is already working on a note.").await?;
        let at = super::local::rfc3339_utc(now_ms);
        Ok(crate::okf::import::proposal(request, &parts, &replies, &model, &at))
    }

    /// Sends each conversation to the chat model in turn, without tools, as one job that [`cancel_okf`] stops.
    async fn ask_once(&self, conversations: Vec<Vec<Message>>, busy: &str) -> Result<(Vec<crate::llm::Reply>, String), ChatFailure> {
        let config = guarded(&self.config).clone();
        if config.base_url.is_empty() || config.model.is_empty() {
            return Err(ChatFailure::new("notConfigured", "Set the chat server's address and model in Settings → Endpoints first."));
        }
        let endpoint = Endpoint::new(&config.base_url, &config.model)?;
        let token = self.secrets.get(Slot::Chat).map_err(|e| ChatFailure::new("secret", e.to_string()))?;
        let client = self.client.clone();
        let task = {
            let mut converting = guarded(&self.converting);
            if converting.as_ref().is_some_and(|r| !r.is_finished()) {
                return Err(ChatFailure::new("busy", busy));
            }
            let task = tokio::spawn(async move {
                let mut replies = Vec::with_capacity(conversations.len());
                for messages in conversations {
                    replies.push(client.chat(&endpoint, token.as_deref(), &messages, &[], |_| {}).await?);
                }
                Ok::<_, LlmError>(replies)
            });
            *converting = Some(task.abort_handle());
            task
        };
        let joined = task.await;
        guarded(&self.converting).take();
        match joined {
            Err(e) if e.is_cancelled() => Err(ChatFailure::new("stopped", "Stopped.")),
            Err(e) => Err(ChatFailure::new("failed", format!("The model's work stopped unexpectedly ({e})."))),
            Ok(replies) => Ok((replies?, config.model)),
        }
    }

    /// Stops a conversion that is still waiting for the model.
    pub fn cancel_okf(&self) -> bool {
        match guarded(&self.converting).take() {
            Some(handle) => {
                handle.abort();
                true
            }
            None => false,
        }
    }

    fn remote(&self, config: &ChatConfig) -> Result<Remote, ChatFailure> {
        let token = |slot| self.secrets.get(slot).map_err(|e| ChatFailure::new("secret", e.to_string()));
        let rerank = if config.rerank_base_url.is_empty() {
            None
        } else {
            Some((Endpoint::new(&config.rerank_base_url, &config.rerank_model)?, token(Slot::Rerank)?))
        };
        Ok(Remote { client: self.client.clone(), chat: Endpoint::new(&config.base_url, &config.model)?, chat_token: token(Slot::Chat)?, rerank })
    }

    fn persist(&self, config: &ChatConfig) -> Result<(), ChatFailure> {
        let text = serde_json::to_string_pretty(config).expect("the chat settings always serialise");
        crate::history::write_private(&self.data.join(CONFIG_FILE), &text)
            .map_err(|e| ChatFailure::new("io", format!("The chat settings could not be saved ({e}).")))
    }
}

fn dto(config: &ChatConfig) -> ChatSettingsDto {
    ChatSettingsDto {
        base_url: config.base_url.clone(),
        model: config.model.clone(),
        use_tools: config.use_tools,
        notes_per_search: config.notes_per_search,
        rerank_base_url: config.rerank_base_url.clone(),
        rerank_model: config.rerank_model.clone(),
        max_rounds: config.max_rounds,
        writes: config.writes,
    }
}

/// The servers note text would go to: the chat server, and the rerank server when one is set.
fn servers(config: &ChatConfig) -> Vec<HostAsk> {
    let mut out = Vec::new();
    for (base, role) in [(&config.base_url, "chat"), (&config.rerank_base_url, "rerank")] {
        if let Ok(endpoint) = Endpoint::new(base, "") {
            let host = endpoint.host().to_string();
            if !out.iter().any(|a: &HostAsk| a.host == host) {
                out.push(HostAsk { place: place(&host), host, role });
            }
        }
    }
    out
}

/// Whether a host is this computer, the local network, or somewhere else, judged from its name alone. No lookup is
/// made: a name that resolves to a private address but does not look like one is called the internet, which errs
/// on the side of the stronger warning.
pub fn place(host: &str) -> Place {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => host.rsplit_once(':').map(|(name, _)| name).unwrap_or(host),
    }
    .to_ascii_lowercase();
    if name == "localhost" || name.ends_with(".localhost") || name == "::1" || name.starts_with("127.") {
        return Place::ThisComputer;
    }
    if let Ok(ip) = name.parse::<std::net::Ipv4Addr>() {
        return if ip.is_private() || ip.is_link_local() { Place::Network } else { Place::Internet };
    }
    // Before the name rules: an IPv6 address has no dot, and would otherwise be taken for a local host name.
    if let Ok(ip) = name.parse::<std::net::Ipv6Addr>() {
        let first = ip.segments()[0];
        let unique_local = first & 0xfe00 == 0xfc00;
        let link_local = first & 0xffc0 == 0xfe80;
        return if unique_local || link_local { Place::Network } else { Place::Internet };
    }
    if name.ends_with(".local") || name.ends_with(".lan") || name.ends_with(".home.arpa") || name.ends_with(".internal") || !name.contains('.') {
        return Place::Network;
    }
    Place::Internet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_placed_by_their_names() {
        for (host, want) in [
            ("localhost:1234", Place::ThisComputer),
            ("127.0.0.1:8080", Place::ThisComputer),
            ("[::1]:11434", Place::ThisComputer),
            ("192.168.1.20:8000", Place::Network),
            ("10.0.0.5", Place::Network),
            ("gpu-box:8000", Place::Network),
            ("llm.lan", Place::Network),
            ("[fd00::2]:80", Place::Network),
            ("[fe80::1]:80", Place::Network),
            ("[2001:db8::1]:443", Place::Internet),
            ("8.8.8.8", Place::Internet),
            ("llm.example.com", Place::Internet),
        ] {
            assert_eq!(place(host), want, "{host}");
        }
    }
}
