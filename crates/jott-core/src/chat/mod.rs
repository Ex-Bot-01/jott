//! Chatting with the notes: one turn of the conversation, from the person's question to the model's answer, with
//! whatever searching and reading the model asks for in between.
//!
//! The loop depends on [`Notes`] rather than on the session, so it can be tested with a few notes in memory and a
//! fake model server. [`VaultSession`](crate::ipc::VaultSession) implements it for real in `session.rs`.

pub mod local;
pub mod okf;
pub mod okf_fields;
mod service;
mod session;
pub use service::{place, Allowed, ChatConfig, ChatFailure, ChatService, ChatSettingsDto, ChatStatus, Here, HostAsk, OkfDraft, Place, TurnDto};
pub use session::SessionNotes;
pub mod tools;

use crate::llm::{Endpoint, LlmClient, LlmError, Message, ToolSpec};
use std::future::Future;
use std::pin::Pin;

/// One search hit, as much of it as the model needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub snippet: Option<String>,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Did np's ranking model reorder these?
    pub reranked: bool,
    /// Something the model should know about how the search ran, such as that it was asked again without reranking.
    pub note: Option<String>,
}

/// What the loop needs from an open folder. Errors are sentences, because they go to the model as a tool result.
pub trait Notes: Send + Sync {
    fn search(&self, query: &str, limit: u8, rerank: bool) -> impl Future<Output = Result<Found, String>> + Send;
    /// A note's text. Paths outside the folder are refused here.
    fn read(&self, rel: &str) -> Result<String, String>;
    /// Every entry in the folder, with whether it is a folder.
    fn list(&self) -> Result<Vec<(String, bool)>, String>;
    /// The folder's name, for the system prompt.
    fn name(&self) -> String;

    /// Every note with its last change, in milliseconds since the Unix epoch.
    fn changed(&self) -> Result<Vec<(String, i64)>, String> {
        Err("this folder cannot say when its notes changed".to_string())
    }

    /// How far np has got with the folder, as the JSON the model is handed.
    fn index_status(&self) -> impl Future<Output = Result<serde_json::Value, String>> + Send {
        async { Err("this folder cannot report on its index".to_string()) }
    }

    /// The open tasks np stored, as the JSON the model is handed.
    fn open_tasks(&self, _filter: TaskFilter) -> impl Future<Output = Result<serde_json::Value, String>> + Send {
        async { Err("this folder cannot list tasks".to_string()) }
    }

    /// Whether something already sits at this path. Paths outside the folder are refused here.
    fn exists(&self, rel: &str) -> Result<bool, String> {
        Ok(self.read(rel).is_ok())
    }

    /// Writes a note's whole text, creating it and the folders it needs. Paths outside the folder are refused here.
    fn write(&self, _rel: &str, _text: &str) -> Result<(), String> {
        Err("this folder cannot be changed".to_string())
    }
}

/// Whether the model may change notes, and whether the person is asked first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WritePolicy {
    /// Read only: the writing tools are not offered.
    Off,
    /// Every change is shown to the person, who allows or declines it.
    Ask,
    /// Changes are made without asking.
    Allow,
}

/// Where a turn waits for the person to allow a change.
pub trait Approvals: Send + Sync {
    /// Starts waiting for an answer before the question is shown, so an answer cannot arrive before anyone listens.
    /// The future answers `false` when the change was declined or the turn ended first.
    fn ask(&self) -> (u64, Pin<Box<dyn Future<Output = bool> + Send>>);
    /// The person allowed every change for the rest of this conversation.
    fn allow_all(&self) -> bool {
        false
    }
}

/// Nobody is there to ask, so every change is declined.
pub struct NoApprovals;

impl Approvals for NoApprovals {
    fn ask(&self) -> (u64, Pin<Box<dyn Future<Output = bool> + Send>>) {
        (0, Box::pin(async { false }))
    }
}

/// A change the model wants to make, as the person is shown it before it happens.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: u64,
    /// `create`, `append`, `edit` or `replace`.
    pub action: &'static str,
    pub path: String,
    /// "create ideas/garden.md", for the card's heading.
    pub summary: String,
    /// The text that goes away, when any does.
    pub removed: Option<String>,
    /// The text that arrives.
    pub added: String,
}

/// What the model may narrow `open_tasks` by. Dates are `YYYY-MM-DD`; `folder` is a path prefix.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub struct TaskFilter {
    pub folder: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub limit: Option<u32>,
}

/// The servers a turn talks to, with their tokens already read from the credential store.
#[derive(Clone)]
pub struct Remote {
    pub client: LlmClient,
    pub chat: Endpoint,
    pub chat_token: Option<String>,
    pub rerank: Option<(Endpoint, Option<String>)>,
}

/// The limits and switches for a turn. The defaults are the design's.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatSettings {
    /// How many hits a search hands the model unless it asks for another number.
    pub notes_per_search: u8,
    /// How many times the model may call tools before it has to answer.
    pub max_rounds: u8,
    /// How much of one note `read_note` returns, in characters.
    pub read_cap: usize,
    /// How much of each note the external reranker reads, and how many notes one call may rank.
    pub rerank_doc_cap: usize,
    pub rerank_max_docs: usize,
    /// Can np rerank here (the stage exists and its model is on disk)?
    pub local_rerank: bool,
    /// Offer tools at all. Off when the person switched them off or the server refused them earlier.
    pub use_tools: bool,
    /// Without tools: how many notes go into the prompt, and how much of each.
    pub fallback_notes: usize,
    pub fallback_note_cap: usize,
    /// The person's clock, for `current_time` and for the dates the other tools print.
    pub local_time: local::LocalTime,
    /// Does this np keep tasks (`items.list`)? `open_tasks` is offered only then.
    pub tasks: bool,
    /// Whether the model may change notes. Off here, so a loop built from the defaults only reads; the chat service
    /// sets the person's choice.
    pub writes: WritePolicy,
    /// What "now" is, in milliseconds since the Unix epoch. `None` reads the system clock; tests pin it.
    pub now_ms: Option<i64>,
}

impl ChatSettings {
    pub fn now_ms(&self) -> i64 {
        self.now_ms.unwrap_or_else(|| {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
        })
    }
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            notes_per_search: 8,
            // Sorting one long note into several others takes a read in parts, a few searches and a write per note,
            // so the cap has to leave room for real work. It still says so in the panel when it is reached.
            max_rounds: 24,
            read_cap: 12_000,
            rerank_doc_cap: 4_000,
            rerank_max_docs: 40,
            local_rerank: false,
            use_tools: true,
            fallback_notes: 5,
            fallback_note_cap: 4_000,
            local_time: local::LocalTime::default(),
            tasks: false,
            writes: WritePolicy::Off,
            now_ms: None,
        }
    }
}

/// What the window hears while a turn runs, as `{"type": "text" | "working" | "step" | "notice" | "changed", "text": …}`,
/// or `{"type": "approval", "text": {…}}` for a change waiting for the person.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "type", content = "text", rename_all = "lowercase")]
pub enum ChatEvent {
    /// More of the answer.
    Text(String),
    /// A tool is running: "searching “buzzards”". The window shows it with a running clock until its step arrives,
    /// so a slow search reads as slow rather than hung.
    Working(String),
    /// A tool ran: the account for the folded line under the answer.
    Step(String),
    /// Something the person should know about how this answer was made.
    Notice(String),
    /// The model wants to change a note and waits for the person's answer.
    Approval(ApprovalRequest),
    /// A note was written, so the tree and an open editor should look again.
    Changed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnOutcome {
    pub text: String,
    /// Notes the model read (or, without tools, was given), in order, once each.
    pub used: Vec<String>,
    /// Notes the model created or changed, in order, once each.
    pub changed: Vec<String>,
    /// The server refused tools during this turn, so the turn searched first instead. The conversation should stop
    /// offering them.
    pub tools_refused: bool,
}

/// Runs one turn. `history` is the conversation so far and grows by this turn's messages, so the next turn sees
/// them. On an error, `history` is left as it was before the turn. Nobody is asked about changes, so with
/// [`WritePolicy::Ask`] every change is declined; [`run_turn_with`] takes someone to ask.
pub async fn run_turn<N: Notes>(
    notes: &N,
    remote: &Remote,
    settings: &ChatSettings,
    history: &mut Vec<Message>,
    question: &str,
    emit: impl FnMut(ChatEvent) + Send,
) -> Result<TurnOutcome, LlmError> {
    run_turn_with(notes, remote, settings, history, question, &NoApprovals, emit).await
}

/// [`run_turn`], asking `approvals` before each change when the policy says to ask.
pub async fn run_turn_with<N: Notes, A: Approvals + ?Sized>(
    notes: &N,
    remote: &Remote,
    settings: &ChatSettings,
    history: &mut Vec<Message>,
    question: &str,
    approvals: &A,
    mut emit: impl FnMut(ChatEvent) + Send,
) -> Result<TurnOutcome, LlmError> {
    let mut working = history.clone();
    if working.is_empty() {
        working.push(Message::system(system_prompt(&notes.name(), settings.use_tools && settings.writes != WritePolicy::Off)));
    }
    let mut outcome = if settings.use_tools {
        match with_tools(notes, remote, settings, &mut working, question, approvals, &mut emit).await {
            Err(LlmError::ToolsRefused(why)) => {
                emit(ChatEvent::Notice(format!(
                    "This model cannot call tools ({why}), so Jott searched for your question and gave it the best notes instead."
                )));
                working = history.clone();
                if working.is_empty() {
                    working.push(Message::system(system_prompt(&notes.name(), false)));
                }
                let mut outcome = searched_first(notes, remote, settings, &mut working, question, &mut emit).await?;
                outcome.tools_refused = true;
                outcome
            }
            other => other?,
        }
    } else {
        searched_first(notes, remote, settings, &mut working, question, &mut emit).await?
    };
    outcome.used = once_each(outcome.used);
    outcome.changed = once_each(outcome.changed);
    *history = working;
    Ok(outcome)
}

fn once_each(paths: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(paths.len());
    for path in paths {
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

fn system_prompt(folder: &str, writes: bool) -> String {
    let mut prompt = format!(
        "You are the assistant in Jott, a notes app. You work with the notes in the folder \u{201c}{folder}\u{201d}.\n\
         - Find and read the relevant notes before you answer. Use the tools when you have them.\n\
         - A long note arrives in parts: when read_note answers `truncated`, call it again with `next_offset` until \
         you have read what you need.\n\
         - Answer from what the notes say. When they do not contain the answer, say so plainly.\n\
         - When the question depends on today's date, check the current time first.\n\
         - Cite every note you used by its path in backticks, for example `field-log/2026-11-14.md`.\n\
         - Never invent a path or a quotation.\n\
         - Keep going until the task is done. Before a group of tool calls, say in one short sentence what you are \
         about to do."
    );
    if writes {
        prompt.push_str(
            "\n- You can change notes with create_note, append_to_note, edit_note and write_note. The person may be \
             asked to allow each change, so make each one complete and focused, and do not repeat a change that was \
             declined.\n\
             - Keep the person's own text. Do not delete or shorten a note unless they asked for that; when you sort \
             or copy content into other notes, leave the source note as it is unless told otherwise.\n\
             - Prefer append_to_note and edit_note for existing notes; use write_note only to rewrite a whole note.\n\
             - Link notes with standard Markdown links, for example [Garden](ideas/garden.md).",
        );
    }
    prompt
}

async fn with_tools<N: Notes, A: Approvals + ?Sized>(
    notes: &N,
    remote: &Remote,
    settings: &ChatSettings,
    working: &mut Vec<Message>,
    question: &str,
    approvals: &A,
    emit: &mut (impl FnMut(ChatEvent) + Send),
) -> Result<TurnOutcome, LlmError> {
    let specs = tools::specs(settings, remote);
    working.push(Message::user(question));
    let mut used = Vec::new();
    let mut changed = Vec::new();
    let mut rounds = 0u8;
    loop {
        // Past the cap the model is asked once more with no tools, so it answers with what it has.
        let offered: &[ToolSpec] = if rounds < settings.max_rounds { &specs } else { &[] };
        let reply = remote.client.chat(&remote.chat, remote.chat_token.as_deref(), working, offered, |t| emit(ChatEvent::Text(t.to_string()))).await?;
        if reply.tool_calls.is_empty() || offered.is_empty() {
            working.push(Message::assistant(reply.text.clone(), Vec::new()));
            return Ok(TurnOutcome { text: reply.text, used, changed, tools_refused: false });
        }
        working.push(Message::assistant(reply.text, reply.tool_calls.clone()));
        for call in &reply.tool_calls {
            let (name, arguments) = (call.function.name.as_str(), call.function.arguments.as_str());
            emit(ChatEvent::Working(tools::working_line(name, arguments)));
            let ran = if tools::is_write(name) && settings.writes != WritePolicy::Off {
                match tools::plan_write(notes, name, arguments) {
                    Err(refused) => refused,
                    Ok(plan) => {
                        let allowed = if settings.writes == WritePolicy::Allow || approvals.allow_all() {
                            true
                        } else {
                            let (id, answer) = approvals.ask();
                            emit(ChatEvent::Working(format!("waiting for you to allow: {}", plan.summary())));
                            emit(ChatEvent::Approval(plan.request(id)));
                            answer.await
                        };
                        if allowed {
                            let (ran, wrote) = tools::apply_write(notes, &plan);
                            if let Some(path) = wrote {
                                emit(ChatEvent::Changed(path.clone()));
                                changed.push(path);
                            }
                            ran
                        } else {
                            tools::declined(&plan)
                        }
                    }
                }
            } else {
                tools::run(notes, remote, settings, name, arguments).await
            };
            emit(ChatEvent::Step(ran.summary));
            used.extend(ran.read);
            working.push(Message::tool_result(&call.id, ran.result));
        }
        rounds += 1;
        if rounds == settings.max_rounds {
            emit(ChatEvent::Notice(format!(
                "The model looked {rounds} times, which is the limit, so it was asked to answer with what it found. \
                 Settings → Chat can raise the limit."
            )));
        }
    }
}

/// For a model without tool calling: search with the question, put the best notes into the message, and ask once.
async fn searched_first<N: Notes>(
    notes: &N,
    remote: &Remote,
    settings: &ChatSettings,
    working: &mut Vec<Message>,
    question: &str,
    emit: &mut (impl FnMut(ChatEvent) + Send),
) -> Result<TurnOutcome, LlmError> {
    let mut used = Vec::new();
    let mut context = String::new();
    match notes.search(question, settings.notes_per_search, settings.local_rerank).await {
        Ok(found) => {
            let reranked = if found.reranked { " · reranked" } else { "" };
            emit(ChatEvent::Step(format!("searched \u{201c}{question}\u{201d} · {} found{reranked}", found.hits.len())));
            for hit in found.hits.iter().take(settings.fallback_notes) {
                if let Ok(text) = notes.read(&hit.path) {
                    let (text, truncated) = tools::cap(&text, settings.fallback_note_cap);
                    let cut = if truncated { "\n[…the rest of this note was left out]" } else { "" };
                    context.push_str(&format!("### `{}`\n{text}{cut}\n\n", hit.path));
                    emit(ChatEvent::Step(format!("read {}", hit.path)));
                    used.push(hit.path.clone());
                }
            }
        }
        Err(why) => emit(ChatEvent::Notice(format!("The search did not run ({why}), so the model answers without notes."))),
    }
    let message = if context.is_empty() {
        format!("No notes matched this question.\n\nQuestion: {question}")
    } else {
        format!("These notes from the folder may help:\n\n{context}Question: {question}")
    };
    working.push(Message::user(message));
    let reply = remote.client.chat(&remote.chat, remote.chat_token.as_deref(), working, &[], |t| emit(ChatEvent::Text(t.to_string()))).await?;
    working.push(Message::assistant(reply.text.clone(), Vec::new()));
    Ok(TurnOutcome { text: reply.text, used, changed: Vec::new(), tools_refused: false })
}
