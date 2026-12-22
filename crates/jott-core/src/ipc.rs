//! The command surface the webview talks to (§9, §12, §13). It lives in the core rather than in the
//! shell for one reason: everything here is testable headless, and a shell that compiles only on a
//! desktop cannot be the place where "does the webview get told about an escaping path?" is decided.
//! `apps/shell/src/ipc.rs` is a thin `#[tauri::command]` layer over these functions.
//!
//! Two standing rules:
//!
//! * **The webview is not a trusted caller.** Every `rel` goes through the same [`PathGuard`] as
//!   everywhere else, and its verdict reaches the front end as a `kind` it can branch on.
//! * **Answers carry facts, not adjectives.** A save returns the hash that landed; a delete says where
//!   the file went; a search says which halves answered. The window never has to guess what happened.

use crate::sync::guarded;
use crate::diagnostics::{now_ms, Journal, LocalRecord, RequestRecord, Trace, TraceEvent, TraceKind};
use crate::history::{History, HistoryFault, HistoryStatus};
use crate::ingest::queue::{IngestEvent, IngestQueue};
use crate::np::handshake::NpInfo;
use crate::np::pool::NpPool;
use crate::np::resolve::{install_hint, NpMissing, NpSource, Os};
use crate::vault::buffers::{self, MirroredBuffer};
use crate::vault::files::{self, FileError};
pub use crate::vault::images::{
    ImageCatalogEntryDto, SavedImageDto, TagEntryDto, VaultImageDto, VaultIndexExtrasDto,
};
pub use crate::vault::links::{
    BacklinkDto, LinkRewriteDto, NoteLinksViewDto, OutgoingLinkDto, RelinkPlanDto, UnresolvedLinkDto,
};
use crate::vault::stamps::{StampState, Stamps};
use crate::vault::store::Consent;
use crate::vault::walk::{self, EntryKind, TreeEntry};
use crate::vault::watch::{self as watch, SelfWrites, VaultWatch};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What a command says when it refuses. `kind` is for the front end to branch on; `message` is np's or
/// the walk's own sentence, shown as it came (§4).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IpcError {
    pub kind: ErrorKind,
    pub message: String,
}

// `camelCase` for the webview's union in `src/lib/ipc.ts`; the contract test pins every spelling, because a
// kind that arrives as `EscapesRoot` while the front end matches on `escapesRoot` is a silent fall-through.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    EscapesRoot,
    NotFound,
    AlreadyExists,
    IntoItself,
    TooLarge,
    NotUtf8,
    NpGenerated,
    /// A name Jott will not write: a Windows device stem (`nul`, `aux`, `com1`), where the bytes would go to the
    /// device instead of the folder and the save would still report success (§5).
    ReservedName,
    NoVault,
    /// np could not be reached, or never answered: not installed, not runnable, killed mid-request, or silent past
    /// its deadline. Nothing about the *content* of a request.
    NpGone,
    /// np answered, and Jott could not read the answer: a report missing a key it needs. Not `NpGone`, because np
    /// is running and replying, and telling someone to install a program that is answering their requests is the
    /// mistake this repo made in v0.0.6 with "np ended before answering"; not `NpRefused` either, because np did not
    /// refuse anything — Jott's reader did. A future np that renames one counter would otherwise stop all indexing
    /// behind a sentence telling the person to fix something that is not broken (issue #11).
    NpShape,
    /// np is running and refused this request — `-32000` "workspace … is not a directory that exists", `-32602`
    /// bad params, anything else it chose to answer with. Its sentence is the message (§4).
    NpRefused,
    /// np answered `-32601`: this build does not implement what Jott asks for, which in practice means too old.
    NpTooOld,
    /// Jott was asked for a search mode it cannot map to one of note-processor's labels. This is Jott's own verdict,
    /// raised at the boundary rather than deep in a request: the front end and core are two languages with no
    /// compiler between them, so an unknown label has to arrive as a sentence naming what is accepted, not as a
    /// silent `hybrid`.
    BadMode,
    /// No git Jott can use: none installed, the one chosen in Settings does not run, or it is older than the floor.
    /// The sentence names which, and the Settings panel carries the install route.
    GitMissing,
    /// A one-line edit Jott was asked to make (a tick on the start page) found the line no longer saying what np
    /// indexed. Nothing was written; the note has to be opened to see what it says now.
    ChangedOnDisk,
    /// A versions or sync step did not happen: git's own sentence, or Jott's reason (a login in a remote address, a
    /// vault inside somebody else's repository, a remote whose history is unrelated).
    History,
    Io,
}

impl From<FileError> for IpcError {
    fn from(source: FileError) -> IpcError {
        let (kind, message) = match source {
            FileError::EscapesRoot { .. } => (ErrorKind::EscapesRoot, source.to_string()),
            FileError::NotFound { .. } => (ErrorKind::NotFound, source.to_string()),
            FileError::AlreadyExists { .. } => (ErrorKind::AlreadyExists, source.to_string()),
            FileError::IntoItself { .. } => (ErrorKind::IntoItself, source.to_string()),
            FileError::TooLarge { .. } => (ErrorKind::TooLarge, source.to_string()),
            FileError::NpGenerated { .. } => (ErrorKind::NpGenerated, source.to_string()),
            FileError::ReservedName { .. } => (ErrorKind::ReservedName, source.to_string()),
            FileError::Io { .. } => (ErrorKind::Io, source.to_string()),
        };
        IpcError { kind, message }
    }
}

/// The registry's refusals, kept as they were written.
///
/// Every arm of [`StoreError`] already names the folder and says what is wrong with it, which is §4's shape, so
/// nothing is wrapped around it. That matters most for `NotADirectory`: it is what a recents pick answers when the
/// folder has been deleted or moved since, and the person reading it needs the path they clicked, not
/// "could use : something" with the path buried in the middle.
impl From<crate::vault::store::StoreError> for IpcError {
    fn from(source: crate::vault::store::StoreError) -> IpcError {
        IpcError { kind: ErrorKind::Io, message: source.to_string() }
    }
}

impl From<HistoryFault> for IpcError {
    fn from(fault: HistoryFault) -> IpcError {
        let kind = match fault {
            HistoryFault::GitMissing(_) => ErrorKind::GitMissing,
            HistoryFault::History(_) => ErrorKind::History,
        };
        IpcError { kind, message: fault.to_string() }
    }
}

impl IpcError {
    /// The window asked for a search mode Jott cannot ask np for. The message names every label that works, because
    /// the person reading it is the one who has to say which they meant.
    pub fn bad_mode(label: &str) -> IpcError {
        IpcError {
            kind: ErrorKind::BadMode,
            message: format!(
                "Jott does not know the search mode \"{label}\". It can ask note-processor for: {}.",
                crate::np::Mode::LABELS.join(", ")
            ),
        }
    }

    /// For the shell's own commands when no vault is open (§9's empty state asks for a folder instead).
    pub fn no_vault() -> IpcError {
        IpcError { kind: ErrorKind::NoVault, message: "no vault is open".into() }
    }

    /// The one refusal with no more specific kind: the filesystem said no, in its own words.
    pub fn io(rel: &str, source: impl std::fmt::Display) -> IpcError {
        IpcError { kind: ErrorKind::Io, message: format!("could not use {rel}: {source}") }
    }

    /// A JSON-RPC fault, sorted into the kind that says what actually happened.
    ///
    /// The distinction is worth two new kinds because every fault used to arrive as `npGone`, which told a person
    /// to go install something that was running fine and had just refused them — the same class of mislabelling
    /// that cost the v0.0.6 release ("np ended before answering", which was Jott forgetting to say `serve`).
    ///
    /// `-32603` stays `npGone` on purpose: our own transport failures flatten to that code, so it means "no answer
    /// came", whether np's doing or ours.
    pub fn np_fault(fault: &crate::np::NpFault) -> IpcError {
        let message = fault.message.clone();
        let kind = match fault.code {
            -32601 => return IpcError {
                kind: ErrorKind::NpTooOld,
                message: format!("{message} — Jott needs np {} or newer", version_text()),
            },
            crate::np::SHAPE_FAULT_CODE => ErrorKind::NpShape,
            // np is there and still busy; to the window that reads the same as no answer at all.
            crate::np::client::TIMEOUT_CODE => ErrorKind::NpGone,
            // Ours or np's, `-32603` means no usable answer came — and after issue #11 it can no longer also mean
            // "an answer came that we could not read", which is what made this arm lie about np being absent.
            -32603 => ErrorKind::NpGone,
            _ => ErrorKind::NpRefused,
        };
        IpcError { kind, message }
    }
}

/// One task, as the start page reads it: np's item in the window's spelling (np 0.9.0 `items.list`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ItemDto {
    pub path: String,
    pub title: Option<String>,
    pub line: u64,
    pub text: String,
    /// `open`, `done` or `paused`.
    pub state: String,
    pub anchor: Option<String>,
    pub depth: u64,
    pub parent_line: Option<u64>,
    pub date: String,
    /// `frontmatter`, `filename` or `mtime`.
    pub date_source: String,
}

impl From<crate::np::NpItem> for ItemDto {
    fn from(item: crate::np::NpItem) -> ItemDto {
        ItemDto {
            path: item.path,
            title: item.title,
            line: item.line,
            text: item.text,
            state: item.state,
            anchor: item.anchor,
            depth: item.depth,
            parent_line: item.parent_line,
            date: item.date,
            date_source: item.date_source,
        }
    }
}

/// `list_items`'s answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ItemsDto {
    /// `false` when nobody has scanned this vault — the empty list then says nothing about what is open.
    pub indexed: bool,
    pub total: u64,
    pub truncated: bool,
    pub items: Vec<ItemDto>,
}

/// Which tasks the window asks for. Mirrors np's filter; absent fields are np's "no filter".
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ItemsQuery {
    pub state: Vec<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub prefix: Option<String>,
    pub exclude: Vec<String>,
    pub anchor: Option<String>,
    pub limit: Option<u64>,
}

/// What opening today did.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TodayOutcome {
    /// `daily/YYYY-MM-DD.md`.
    pub rel: String,
    /// `false` when the file was already there and nothing was written.
    pub created: bool,
    /// The day the carried tasks came from, when there was one.
    pub carried_from: Option<String>,
    pub carried: u64,
    /// How many original lines got their new ID written onto them.
    pub tagged: u64,
    /// Carried tasks whose original line no longer said what np reported, so no ID went onto it. They are carried
    /// anyway, as new tasks; their originals stay as they were.
    pub untagged: u64,
}

/// One row of the tree, as the window sees it. `mtimeMs` rather than a timestamp object because a
/// webview has one shape for time and it is not `{"secs":…,"nanos":…}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NodeEntry {
    pub rel: String,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime_ms: Option<u64>,
    pub state: Option<StampState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VaultListing {
    pub vault: String,
    pub nodes: Vec<NodeEntry>,
    /// Folders the walk could not read, named. A tree that silently omits a folder is a lie by
    /// omission (§4), so the window says this out loud.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteContent {
    pub rel: String,
    pub text: String,
    /// Hash of these bytes — what a save has to produce for the buffer to count as saved (§11).
    pub hash: String,
    pub disk_hash: String,
    pub disk_mtime_ms: u64,
    /// §18.13: unsaved text mirrored from an earlier session, newer than the file. The window offers it;
    /// it does not paste it over the buffer silently.
    pub mirrored: Option<MirroredText>,
    /// Jott may show this file and may not write it. True for what note-processor publishes at the vault root
    /// (`INDEX.md` and its shards), which used to be refused outright — so a person who wondered what the index
    /// said got nothing at all, and no reason.
    pub readonly: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MirroredText {
    pub text: String,
    pub mtime_ms: u64,
    /// The hash the buffer had when it was mirrored, so "same as what is on screen" is checkable.
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WriteResult {
    /// The hash of the bytes that landed — read back from the file, not computed from the request.
    pub hash: String,
    pub mtime_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RenameOutcome {
    /// Detection only in M1 (§13): the window warns before the rename or reports after it, and Plan 2
    /// rewrites them.
    pub incoming_links: Vec<LinkRefDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkRefDto {
    pub src: String,
    pub line: u32,
    pub target: String,
}

// No `Eq`: np's scores are floats, and pretending otherwise would mean deciding what `NaN` equals.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub hits: Vec<HitDto>,
    /// np's own word for which half answered — `hybrid`, `keyword`, `vector` (§18.11).
    pub mode: String,
    pub vectors: bool,
    pub offline: bool,
    pub reason: Option<String>,
    /// 0.4.0+: has this folder ever been scanned? `None` from an older np, which cannot say — the window must not
    /// read that as "no", because it is the difference between two different sentences to a person (§4).
    pub indexed: Option<bool>,
    /// Did the keyword half run? …and the vector half. np's `mode` word said `hybrid` for keyword-only searches
    /// until 0.4.0 fixed it (#5), so these are what the window is allowed to claim about a result.
    pub keyword_used: Option<bool>,
    pub semantic_used: Option<bool>,
    /// np's own sentence about this answer ("never been scanned", "the model was fetched by this search"). Named
    /// `notice` rather than `note` because everywhere else in Jott a note is somebody's file.
    pub notice: Option<String>,
    /// 0.5.x+: did np widen any term to word beginnings? `None` from an older np that has no such flag — the window
    /// prints "did not widen" and "did not say" as different sentences (§4).
    pub prefix_used: Option<bool>,
    /// Which words np widened, in its own words. The header may name these and nothing else.
    pub prefix_terms: Vec<String>,
    /// What the rerank stage did with this list. `None` from an np that has no stage (before 0.7.0).
    pub rerank: Option<RerankDto>,
}

/// The rerank stage's account of one answer (np 0.7.0, F51), in the shape the window reads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RerankDto {
    /// Did the ranking model reorder the top of this list?
    pub ran: bool,
    /// np's token for why it did not (`disabled`, `no-candidates`, …), or Jott's own `unavailable` when np refused
    /// the explicit request and Jott answered without the stage rather than failing the search.
    pub reason: Option<String>,
    /// np's sentence about a decline, verbatim.
    pub notice: Option<String>,
    /// How many hits the model scored.
    pub candidates: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HitDto {
    pub path: String,
    /// np's snippet with its `[` `]` marks left in: they are not escaped, so the window renders this as
    /// text and highlights its own matches (§18.11).
    /// np's snippet with its `[` `]` marks left in — they are not escaped, so the window renders this
    /// as text and highlights its own matches (§18.11). Absent when np returned none.
    pub snippet: Option<String>,
    pub kind: String,
    pub score: f64,
    pub bm25: Option<f64>,
    pub cosine: Option<f64>,
    /// Did this row match a word that was typed? `false` means np reached it by a **word beginning** and the row says
    /// so. `null` means np never word-tested it — a meaning-only hit — which is not the same as a yes.
    pub matched_exactly: Option<bool>,
    /// The ranking model's raw score for this hit, and where it sat before and after the reorder (1-based). All
    /// three `null` when the stage did not score this hit — beyond the top N, a figure, or no stage at all.
    pub rerank_score: Option<f64>,
    pub rerank_rank_before: Option<u32>,
    pub rerank_rank_after: Option<u32>,
    pub source_note: Option<String>,
    pub linked_notes: Vec<String>,
    pub linked_from: u32,
}

/// The receipt a consent button got back, in the shape the window can render (0.5.x, note-processor#7).
///
/// `auto_fetch` is one of four words — `written`, `untouched`, `noConfigPath`, `failed` — because "Jott wrote its key"
/// and "Jott could not write its key" are different instructions to a person, and the wire has to be able to tell them
/// apart. The TypeScript union in `ipc.ts` is pinned against these keys by `ipc.test.ts`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConsentAnswerDto {
    pub granted: bool,
    /// np's own refusal sentence, unchanged. Non-null means np did not do the thing.
    pub np_refused: Option<String>,
    /// Which settings np moved itself, in the order it named them.
    pub changed: Vec<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    /// The file np says it wrote, as a path string. `None` means np did not say — not "the file you would guess".
    pub persisted_to: Option<String>,
    pub fetch_bytes: Option<u64>,
    pub auto_fetch: String,
    /// The sentence naming the file when `auto_fetch` is `failed`.
    pub auto_fetch_error: Option<String>,
}

impl From<crate::ingest::consent::ConsentReceipt> for ConsentAnswerDto {
    fn from(receipt: crate::ingest::consent::ConsentReceipt) -> ConsentAnswerDto {
        use crate::ingest::consent::AutoFetch;
        let (auto_fetch, auto_fetch_error) = match &receipt.auto_fetch {
            AutoFetch::Written => ("written".to_string(), None),
            AutoFetch::Untouched => ("untouched".to_string(), None),
            AutoFetch::NoConfigPath => ("noConfigPath".to_string(), None),
            AutoFetch::Failed { sentence } => ("failed".to_string(), Some(sentence.clone())),
        };
        ConsentAnswerDto {
            granted: receipt.granted,
            np_refused: receipt.np_refused,
            changed: receipt.changed,
            provider: receipt.provider,
            model: receipt.model,
            persisted_to: receipt.persisted_to.map(|path| path.display().to_string()),
            fetch_bytes: receipt.fetch_bytes,
            auto_fetch,
            auto_fetch_error,
        }
    }
}

/// What `np://missing` carries: the reason, and the instructions for *this* platform (§2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NpMissingPayload {
    pub message: String,
    pub install_hint: String,
}

// ---- the diagnostics snapshot (specs/2026-11-13-diagnostics-drawer-design.md) ----
//
// Four small DTOs with closed key sets, because the drawer is TypeScript written against shapes Rust does not
// check. Same rule as `VaultListing`: the keys are the contract, and a test compares them to the TS types.

/// Whether a slot holds a live np child. Three answers, because "not needed yet" is normal at startup while
/// "was there, now gone" usually means np died — a drawer that blurs the two teaches people to ignore it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionState {
    Up,
    Idle,
    Down,
}

/// What this run is talking to, and where its own files are. `np_version` is what the handshake answered; in a
/// running app that is always at or above the floor, because the version check happened before this session
/// existed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub np_version: Option<String>,
    /// Which np binary this run resolved. On a machine with two installs, this is the fastest sentence on screen.
    pub np_path: Option<String>,
    pub protocol: Option<u32>,
    pub writer: ConnectionState,
    pub reader: ConnectionState,
    /// np's own folder for models and index files.
    pub data_dir: String,
    /// Where *Jott* keeps its state — stamps, mirrored unsaved buffers, this log. Different from `dataDir`, and
    /// worth naming separately when the two are on different drives or one of them is a fallback.
    pub state_dir: String,
    /// True when that is a temporary folder rather than the real app data dir, which happens when the real one is
    /// not writable. Unsaved drafts then live somewhere nobody chose, so the window says so instead of letting
    /// someone discover it by losing a draft.
    pub state_fallback: bool,
    pub log_path: Option<String>,
    /// Bytes in that file, so "send the log" arrives with a sense of how much. `None` when there is no log —
    /// never zero standing in for unknown (§4).
    pub log_bytes: Option<u64>,
    pub consent: Consent,
    /// What np's config says right now about fetching models on its own. `None` when Jott does not know which
    /// config file it is reading.
    pub auto_fetch: Option<bool>,
}

impl RuntimeInfo {
    pub const KEYS: [&'static str; 12] = [
        "npVersion", "npPath", "protocol", "writer", "reader", "dataDir", "stateDir", "stateFallback", "logPath",
        "logBytes", "consent", "autoFetch",
    ];
}

/// What the ingest queue is holding, in words: `backoff` carries `locked` / `offline`, the same two the status
/// line uses. One vocabulary across three surfaces is the point of §11.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueState {
    pub waiting: usize,
    pub held_for_consent: usize,
    pub backoff: Option<String>,
    #[serde(rename = "retryInMs")]
    pub retry_in_ms: Option<u64>,
}

impl QueueState {
    pub const KEYS: [&'static str; 4] = ["waiting", "heldForConsent", "backoff", "retryInMs"];
}

/// Notes by state, walked from disk rather than remembered — a remembered count is exactly what nobody trusts.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultCounts {
    pub notes: usize,
    pub embedded: usize,
    pub indexed: usize,
    pub waiting: usize,
    pub refused: usize,
    /// Folders Jott could not read, counted apart from refused notes because the sentence differs: one is about a
    /// folder's permissions, the other about a note np would not take.
    pub warnings: usize,
}

impl VaultCounts {
    pub const KEYS: [&'static str; 6] = ["notes", "embedded", "indexed", "waiting", "refused", "warnings"];
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    pub runtime: RuntimeInfo,
    /// Oldest first, like the log file and every other record here; the window renders newest-first itself.
    pub recent: Vec<TraceEvent>,
    pub queue: QueueState,
    pub vault: VaultCounts,
}

impl Diagnostics {
    pub const KEYS: [&'static str; 4] = ["runtime", "recent", "queue", "vault"];
}

/// The session for one open vault: its np pool, its ingest queue, its external-change watcher.
pub struct VaultSession {
    vault: PathBuf,
    /// One line per np request, for the hand-off (§19). `void()` until the shell says where the log lives;
    /// a diagnostic never fails a command, so this is an attachment and not a dependency.
    journal: Arc<Mutex<Arc<Journal>>>,
    /// Which np config file governs fetching, so the drawer can report what it says. `None` when Jott could not
    /// work out where np keeps its config — reported as unknown rather than guessed (§4).
    np_config: Option<PathBuf>,
    /// This run's backend activity, in memory, for the diagnostics drawer. Owned by the session so a second
    /// vault opened in the same run gets its own honest history rather than a shared one it cannot interpret.
    trace: Arc<Trace>,
    /// Where this vault's state lives: stamps, and the mirrored unsaved buffers (§12, §18.13). Named at
    /// open rather than read from the environment, so a test — or a portable build with its data beside
    /// the vault — decides, and nothing in one process depends on another's `$XDG_DATA_HOME`.
    data: PathBuf,
    pool: Arc<NpPool>,
    stamps: Arc<Mutex<Stamps>>,
    queue: Arc<IngestQueue>,
    self_writes: Arc<SelfWrites>,
    changed: tokio::sync::broadcast::Sender<String>,
    watch_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Whether `data` is the temp fallback rather than the real app data dir. Set by [`VaultSession::open`],
    /// which is the only place that decides to fall back; every other constructor passes a folder somebody named.
    state_fallback: std::sync::atomic::AtomicBool,
    /// The watcher pump is a blocking thread that outlives no one else, so it needs telling to stop.
    /// Nothing waits for it on purpose — but a runtime being dropped does wait for its threads, and a
    /// session nobody holds must not hold one open forever.
    stop: Arc<std::sync::atomic::AtomicBool>,
    /// The ranking model's download or install, when Jott started one for this vault. One at a time.
    reranker_job: Arc<Mutex<RerankerJob>>,
    /// The embedding model's download, when the person started one from Settings → Models.
    embedding_job: Arc<Mutex<RerankerJob>>,
    /// Versions and sync. Idle — no git run at all — until history is turned on or the Settings panel asks.
    history: Arc<History>,
    history_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The embedding server from Settings → Models, when the shell attached one. `None` in tests and before attach.
    embed_server: Mutex<Option<Arc<crate::embed_server::EmbedServer>>>,
}

/// What Jott itself is doing about the reranker's bytes. np's marker says what np is doing; this says which child
/// is ours, so closing the folder can stop it and the next open knows the marker it left is stale.
#[derive(Default)]
struct RerankerJob {
    task: Option<tokio::task::JoinHandle<()>>,
    /// `fetching` or `installing` while a child runs.
    busy: Option<&'static str>,
    /// The last attempt's failure, in np's words. Cleared when the next attempt starts.
    error: Option<String>,
}

impl VaultSession {
    /// Open a vault. The pool is not spawned yet — np children appear when they are first asked for
    /// something (Task 5) — but the ingest queue and the watcher start now, because a save should be able
    /// to arrive at any moment and an outside edit should be noticed from the first second.
    pub fn open(np: NpSource, info: NpInfo, vault: &Path, consent: Consent, np_config: Option<PathBuf>) -> Arc<VaultSession> {
        match crate::app_paths::app_data_dir() {
            Ok(data) => VaultSession::open_in(np, info, vault, consent, np_config, data),
            // No writable app data dir means no stamps and no mirrors. The window still opens the folder:
            // reading and writing notes does not need them (§1), and the tree simply has nothing to mark.
            Err(_) => {
                let session =
                    VaultSession::open_in(np, info, vault, consent, np_config, std::env::temp_dir().join("jott-unwritable"));
                // Named in the drawer and in "copy details", because a draft saved into a temp folder that nobody
                // was told about is a lost draft with an extra step.
                session.state_fallback.store(true, std::sync::atomic::Ordering::Relaxed);
                session.local(LocalRecord::new("state-root-fallback").with_detail(std::env::temp_dir().join("jott-unwritable").display().to_string()));
                session
            }
        }
    }

    /// The same, with the state root named. See [`VaultSession::data`].
    pub fn open_in(
        np: NpSource,
        info: NpInfo,
        vault: &Path,
        consent: Consent,
        np_config: Option<PathBuf>,
        data: PathBuf,
    ) -> Arc<VaultSession> {
        VaultSession::open_in_with(np, info, None, vault, consent, np_config, data)
    }

    /// `open_in`, with the child the app already started at startup handed to the pool as its writer.
    /// Passing `None` is exactly `open_in`.
    pub fn open_in_with(
        np: NpSource,
        info: NpInfo,
        warm: Option<Arc<crate::np::client::NpClient>>,
        vault: &Path,
        consent: Consent,
        np_config: Option<PathBuf>,
        data: PathBuf,
    ) -> Arc<VaultSession> {
        let adopted = warm.is_some();
        let pool = Arc::new(match warm {
            Some(client) => NpPool::with_writer(np, info, client),
            None => NpPool::new(np, info),
        });
        let stamps = Arc::new(Mutex::new(Stamps::with_root(data.clone(), vault)));
        let trace = Arc::new(Trace::default());
        let queue = Arc::new(
            IngestQueue::spawn(pool.clone(), stamps.clone(), vault.to_path_buf()).with_np_config(np_config.clone()),
        );
        // The registry's remembered answer, applied without touching np's config file (§12): opening a
        // vault is not the same event as deciding about a download.
        queue.seed_consent(consent);
        queue.set_trace(trace.clone());
        hold_np_fetching_until_asked(consent, np_config.as_deref());
        // Connection facts belong to the pool, which knows nothing about windows; the session is where that
        // sentence gets translated into a row. A warm child counts as started — it did, at launch.
        let observer_trace = trace.clone();
        pool.set_connection_observer(Box::new(move |which, event| {
            use crate::np::pool::{Connection, ConnectionEvent};
            let name = match which {
                Connection::Writer => "writer",
                Connection::Reader => "reader",
            };
            let detail = match event {
                ConnectionEvent::Started => format!("{name} started"),
                ConnectionEvent::StartFailed(sentence) => format!("{name} could not start: {sentence}"),
                ConnectionEvent::Closed => format!("{name} closed"),
            };
            observer_trace.push(TraceEvent::connection(detail));
        }));
        if adopted {
            trace.push(TraceEvent::connection(
                "writer adopted from the child Jott started at launch".to_string(),
            ));
        }
        let session = Arc::new(VaultSession {
            // One folder, one spelling. The picker can hand back `D:\Notes\` where the registry holds
            // `D:\Notes`, and np keys a workspace by the exact string it is sent — measured, then filed as
            // note-processor#4: alternating spellings cost a full re-add of the vault once. Normalising here
            // covers every downstream user at once: what np is asked about, what the tree header shows, and the
            // keys for stamps and mirrored buffers (which already normalised, so they were disagreeing with np).
            // Lexical, like `to_abs` always is: a symlinked vault stays the folder somebody chose.
            vault: crate::vault::store::to_abs(vault),
            journal: Arc::new(Mutex::new(Arc::new(Journal::void()))),
            np_config: np_config.clone(),
            trace,
            data: data.clone(),
            pool,
            stamps,
            queue,
            // The same registry the write paths record into. A fresh one here would make every save by
            // Jott arrive back as `vault://changed`, and the window would reload the note under the
            // person typing in it.
            self_writes: crate::vault::files::default_self_writes().clone(),
            changed: tokio::sync::broadcast::channel(64).0,
            state_fallback: std::sync::atomic::AtomicBool::new(false),
            watch_task: Mutex::new(None),
            stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            reranker_job: Arc::new(Mutex::new(RerankerJob::default())),
            embedding_job: Arc::new(Mutex::new(RerankerJob::default())),
            history: Arc::new(History::new(&crate::vault::store::to_abs(vault), &data)),
            history_task: Mutex::new(None),
            embed_server: Mutex::new(None),
        });
        // np's config may already name a server. Until the shell attaches Jott's server settings, nothing here is
        // allowed to send it note text.
        if server_named(np_config.as_deref()) {
            session.queue.set_remote(crate::ingest::queue::RemoteGate::Held { host: None, place: None });
        }
        session.start_watching();
        session.start_history();
        session
    }

    /// Attach the hand-off log. Also reaches the ingest queue, so a scan or an embed is recorded where it
    /// happened rather than being reconstructed later from what the window was told.
    pub fn with_journal(self: &Arc<Self>, journal: Arc<Journal>) -> Arc<VaultSession> {
        *guarded(&self.journal) = journal.clone();
        self.queue.set_journal(journal);
        Arc::clone(self)
    }

    /// Where the log goes, for whoever opens a second window on the same vault.
    pub fn journal(&self) -> Arc<Journal> {
        guarded(&self.journal).clone()
    }

    pub fn vault(&self) -> &Path {
        &self.vault
    }

    pub fn pool(&self) -> &Arc<NpPool> {
        &self.pool
    }

    pub fn queue(&self) -> &Arc<IngestQueue> {
        &self.queue
    }

    /// `vault://changed` for the window: paths somebody outside Jott touched, our own saves excluded.
    pub fn subscribe_changes(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.changed.subscribe()
    }

    /// `ingest://event`: everything the status line has to say (§11). The queue turns np's progress into
    /// these, so the webview never sees a raw np frame and never has to interpret one.
    /// Everything the diagnostics drawer shows, in one call. Read-only and cheap: it never spawns an np child,
    /// never re-hashes a note that has not moved, and answers whether np is well or not — which is precisely when
    /// the drawer gets opened (§4).
    pub async fn diagnostics(&self) -> Diagnostics {
        use crate::np::pool::SlotState;
        let (writer, reader) = self.pool.slot_states();
        let state = |slot| match slot {
            SlotState::Open => ConnectionState::Up,
            SlotState::Unopened => ConnectionState::Idle,
            SlotState::Gone => ConnectionState::Down,
        };

        let journal = guarded(&self.journal).clone();
        let report = self.queue.report().await;

        // Walked rather than remembered. The digest cache makes this cheap — a vault whose notes have not moved
        // costs a folder read and no hashing.
        let mut counts = VaultCounts::default();
        // A vault that cannot be walked at all reports zeros. That is what is true; inventing a number, or
        // failing the whole snapshot over it, would both be worse than an honest empty panel (§4).
        if let Ok(tree) = crate::vault::walk::walk_with(
            &self.vault,
            &guarded(&self.stamps),
            crate::vault::walk::default_hash_cache(),
        ) {
        for entry in &tree {
            match &entry.state {
                Some(StampState::Embedded) => {
                    counts.notes += 1;
                    counts.embedded += 1;
                }
                Some(StampState::Indexed) => {
                    counts.notes += 1;
                    counts.indexed += 1;
                }
                Some(StampState::Waiting) => {
                    counts.notes += 1;
                    counts.waiting += 1;
                }
                Some(StampState::Refused(reason)) => {
                    counts.notes += 1;
                    // A folder Jott could not read is a warning about a folder, not a note np refused.
                    if reason == "unreadable-dir" {
                        counts.warnings += 1;
                    } else {
                        counts.refused += 1;
                    }
                }
                None => {}
            }
        }
        }

        Diagnostics {
            runtime: RuntimeInfo {
                np_version: Some(self.pool.info().version.clone()),
                np_path: Some(self.pool.binary().to_string_lossy().into_owned()),
                protocol: Some(u32::from(self.pool.info().protocol)),
                writer: state(writer),
                reader: state(reader),
                data_dir: self.pool.info().data_dir.clone(),
                state_dir: self.data.to_string_lossy().into_owned(),
                state_fallback: self.state_fallback.load(std::sync::atomic::Ordering::Relaxed),
                log_path: journal.file().map(|p| p.to_string_lossy().into_owned()),
                log_bytes: journal.size(),
                consent: self.queue.consent(),
                auto_fetch: self.np_config.as_deref().map(crate::ingest::consent::auto_fetch_allowed),
            },
            recent: self.trace.recent(),
            queue: QueueState {
                waiting: report.waiting,
                held_for_consent: report.held_for_consent,
                backoff: report.backoff,
                retry_in_ms: report.retry_in_ms,
            },
            vault: counts,
        }
    }

    /// The drawer's history: this session's backend activity so far. Kept per session on purpose — two vaults
    /// open in one run have different np children and different reasons to be slow.
    pub fn trace(&self) -> Arc<Trace> {
        self.trace.clone()
    }

    /// ...and its live feed, so a drawer opened mid-run shows what already happened *and* keeps up.
    pub fn trace_events(&self) -> tokio::sync::broadcast::Receiver<TraceEvent> {
        self.trace.subscribe()
    }

    pub fn subscribe_events(&self) -> tokio::sync::broadcast::Receiver<IngestEvent> {
        self.queue.events()
    }

    /// The shortest gap between two rescans this pump may ask for. Two seconds is longer than any scan in the
    /// tester's log (8–39 ms each) and shorter than a person can delete two notes, so it stops a loop without
    /// hiding a real edit. Deletes and renames made inside Jott do not pass through here.
    const RESCAN_FLOOR: std::time::Duration = std::time::Duration::from_secs(2);

    fn start_watching(&self) {
        // No watcher backend is a degraded session, not a failed one: the tree stays as walked and the next save
        // still ingests. The status line says nothing about it, because "no live watch" is not something a user can
        // act on (§4) — but the log says it, because that is the difference between "Jott never noticed my edit"
        // and an unexplained silence.
        let watch = match VaultWatch::start(&self.vault, self.self_writes.clone()) {
            Ok(watch) => watch,
            Err(e) => {
                self.local(LocalRecord::new("watcher-unavailable").with_detail(e.to_string()));
                return;
            }
        };
        let sink = self.changed.clone();
        let stop = self.stop.clone();
        let vault = self.vault.clone();
        let queue = self.queue.clone();
        let journal = self.journal.clone();
        let history = self.history.clone();
        // `next_change` waits on an OS channel with a deadline, so it belongs on a blocking thread: an
        // async task that slept a second at a time would hold a worker hostage. One second is also the
        // longest the pump can be told to stop — a task aborted mid-wait loses that one event, which the
        // next walk reports anyway.
        // When this pump last asked for a walk, or `None` if it never has. A Cell, not a Mutex: one blocking
        // thread owns it, and a lost update would at worst allow one extra walk two seconds early.
        let last_rescan: std::cell::Cell<Option<std::time::Instant>> = std::cell::Cell::new(None);
        let handle = tokio::task::spawn_blocking(move || {
            let mut watch = watch;
            loop {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                // 100 ms is both the longest the pump can be told to stop and the worst delay before the
                // window hears about an outside edit. Task 8's watcher coalesces at a longer interval than
                // this anyway, so it never adds a visible lag of its own.
                if let Some(rel) = watch.next_change(Duration::from_millis(100)) {
                    // Any change, ours or anybody's, is owed a version once things are quiet. Cheap: a timestamp.
                    history.touch();
                    // A file deleted or moved outside Jott leaves the same ghost as one deleted inside it:
                    // the tree re-walks when the window re-lists, but np's index does not, and its own rule
                    // is to mark a gone path stale rather than retire it. Checked rather than assumed — the
                    // event says "this path changed", only the disk says whether it is still there.
                    //
                    // Two conditions were missing, and their absence was a runaway. note-processor renames
                    // `INDEX.md.tmp` into place on every scan (`scan.rs:106`), so inside a vault that is being
                    // indexed *some* path is always vanishing; reading that as a deleted note asks for a scan,
                    // which vanishes another temporary. A tester's log recorded 6,885 scans in 142 seconds —
                    // about 48 a second — with `jott.jsonl` growing the whole time. So now:
                    //   · the path has to be one np could have indexed (`could_be_indexed`: a `.md` that is not
                    //     one of np's catalogues or their temporaries), and
                    //   · rescans asked for *this* way are floored two seconds apart, so any future feedback path
                    //     degrades to slow instead of to runaway.
                    // A delete or rename inside Jott is not rate limited — that is a person acting, once per keypress.
                    if !vault.join(&rel).exists()
                        && watch::could_be_indexed(&rel)
                        && last_rescan.get().is_none_or(|at| at.elapsed() >= Self::RESCAN_FLOOR)
                    {
                        last_rescan.set(Some(std::time::Instant::now()));
                        // Which path, and why: "who asked for this scan?" was the one question this bug's own log
                        // could not answer. A file name is a fact about the vault; no note contents are involved.
                        let _ = guarded(&journal)
                            .clone()
                            .record_local(&LocalRecord::new("rescan").with_rel(&rel).with_detail("gone from disk"));
                        queue.paths_changed();
                    } else if vault.join(&rel).exists() && watch::could_be_indexed(&rel) {
                        // Somebody edited a note we did not write. Before this branch existed the news stopped one
                        // line later — at the window's `vault://changed` broadcast — so the editor showed the new
                        // text while np went on answering from bytes that were no longer on disk. Measured in the
                        // packaged v0.0.31: stamps still claiming `ea76570b…` for a file reading `c0766e69…`, every
                        // marker green, the status line reading `up to date`, and a search for a word typed verbatim
                        // into the note returning six rows all marked *by meaning only* (issue #29).
                        //
                        // `note_saved` rather than `paths_changed`: it queues one path and decides at batch time,
                        // from bytes against stamp, whether anything is owed — so an editor that rewrites identical
                        // bytes on focus costs no round trip, and a sync client's sweep of forty notes coalesces in
                        // the queue's debounce instead of buying forty scans. `SelfWrites` already swallowed our own
                        // saves before they got here (§14), and `could_be_indexed` keeps np's `INDEX.md.tmp` churn
                        // and everything non-markdown out, which is the same pair of fences that ended the
                        // 6,885-scans-in-142-seconds loop above.
                        queue.note_saved(&rel);
                    }
                    let _ = sink.send(rel);
                }
            }
        });
        *guarded(&self.watch_task) = Some(handle);
    }

    /// The tree, from our own walk (Task 7) with the stamps that make §9's markers answerable.
    pub fn listing(&self) -> Result<VaultListing, IpcError> {
        // A read-only copy: the walk asks questions of the stamps and must not hold the shared store.
        let stamps = (*guarded(&self.stamps)).clone();
        let entries: Vec<TreeEntry> = walk::walk(&self.vault, &stamps).map_err(|e| IpcError { kind: ErrorKind::Io, message: e.to_string() })?;
        // Sentences, not codes: `warnings` holds more than walk trouble (the shell adds the nested-vault
        // notice from §8.2 here too), and a list of bare paths would force the window to guess which kind
        // of warning each one is.
        let warnings = entries
            .iter()
            .filter_map(|entry| match &entry.state {
                Some(StampState::Refused(reason)) if reason == "unreadable-dir" => {
                    Some(format!("{} could not be read", entry.rel))
                }
                _ => None,
            })
            .collect();
        Ok(VaultListing {
            vault: self.vault.display().to_string(),
            nodes: entries.into_iter().map(NodeEntry::from).collect(),
            warnings,
        })
    }

    /// A note's text, its hash, what the disk says now, and any mirrored unsaved buffer that is newer
    /// than the file (§18.13).
    pub fn read_note(&self, rel: &str) -> Result<NoteContent, IpcError> {
        let bytes = files::read_note(&self.vault, rel).map_err(IpcError::from)?;
        let path = self.vault.join(rel);
        let disk_hash = crate::hashes::sha256_hex(&bytes);
        let mtime_ms = path
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .map(|when| to_millis(&when))
            .unwrap_or(0);
        let text = String::from_utf8(bytes.clone()).map_err(|_| IpcError {
            kind: ErrorKind::NotUtf8,
            // Jott's limit, not np's verdict: np lossily decodes such bytes and indexes them (Task 7).
            message: format!("{rel} is not text Jott can edit"),
        })?;
        let mirrored = buffers::read_mirror_in(&self.data, &self.vault, rel)
            .filter(|mirror| {
                path.metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .is_some_and(|file_mtime| mirror.newer_than(file_mtime))
            })
            .map(MirroredText::from);
        if mirrored.is_some() {
            // "My note vanished" is usually this: a draft was replayed over what the file says. It has to be in
            // the log, because the person looking tomorrow sees only a file they did not write.
            self.local(LocalRecord::new("mirror-replayed").with_rel(rel));
        }
        // np's catalogues are readable and not writable. The write refusal lives in `files` (and stays there);
        // this flag is so the window can say *read-only* instead of offering a buffer that would fail on save.
        let readonly = !rel.contains('/') && !rel.contains('\\') && crate::vault::walk::is_generated_index(rel);
        Ok(NoteContent {
            rel: rel.to_string(),
            text,
            hash: disk_hash.clone(),
            disk_hash,
            disk_mtime_ms: mtime_ms,
            mirrored,
            readonly,
        })
    }

    /// Write the buffer, tell the queue its bytes changed, and drop the mirror that was standing in for it.
    pub fn save_note(&self, rel: &str, text: &str) -> Result<WriteResult, IpcError> {
        if let Err(e) = files::write_note(&self.vault, rel, text.as_bytes()) {
            self.local(LocalRecord::new("write-failed").with_rel(rel).with_detail(e.to_string()));
            return Err(e.into());
        }
        // The byte count, never the bytes: "was anything written at all" is the question a log answers, and it
        // does not need somebody's sentence to answer it.
        self.local(LocalRecord::new("save").with_rel(rel).with_bytes(text.len() as u64));
        let _ = buffers::clear_mirror_in(&self.data, &self.vault, rel);
        self.queue.note_saved(rel);
        self.history.touch();
        self.write_result(rel)
    }

    /// An empty note, and the folders it needs. Refuses a name that is taken (§9's new-note dialog).
    pub fn create_note(&self, rel: &str) -> Result<WriteResult, IpcError> {
        files::create_note(&self.vault, rel).map_err(IpcError::from)?;
        self.local(LocalRecord::new("created").with_rel(rel));
        self.queue.note_saved(rel);
        self.history.touch();
        self.write_result(rel)
    }

    pub fn create_folder(&self, rel: &str) -> Result<(), IpcError> {
        files::create_folder(&self.vault, rel).map_err(IpcError::from)
    }

    /// Whether anything sits at `rel`. A path that leaves the folder is refused rather than answered.
    pub fn entry_exists(&self, rel: &str) -> Result<bool, IpcError> {
        let path = files::PathGuard::new(&self.vault).resolve(rel).map_err(IpcError::from)?;
        Ok(std::fs::symlink_metadata(path).is_ok())
    }

    /// Mirror text the editor holds but has not written (§18.13). Autosave calls this on its own tick,
    /// which is the difference between "we lose nothing typed" and a promise.
    pub fn mirror_buffer(&self, rel: &str, text: &str) -> Result<(), IpcError> {
        // Guarded like everything else: this one writes into the app data dir rather than the vault, but
        // an escaping `rel` would still let one window overwrite another file's mirror.
        files::PathGuard::new(&self.vault).resolve(rel).map_err(IpcError::from)?;
        // What the buffer was typed against: the file's own mtime right now. That is what makes §18.13's
        // "newer" decidable later, rather than a race between two writes in the same clock tick.
        let base = std::fs::metadata(self.vault.join(rel)).and_then(|m| m.modified()).ok();
        buffers::write_mirror_in(&self.data, &self.vault, rel, text.as_bytes(), base).map_err(|e| IpcError::io(rel, e))
    }

    /// Throw away a mirrored buffer the person chose not to use (§18.13's "Discard it"). Without this the
    /// draft would come back on the next open, which is the opposite of what was just agreed.
    pub fn discard_mirror(&self, rel: &str) -> Result<(), IpcError> {
        files::PathGuard::new(&self.vault).resolve(rel).map_err(IpcError::from)?;
        buffers::clear_mirror_in(&self.data, &self.vault, rel).map_err(|e| IpcError::io(rel, e))?;
        self.local(LocalRecord::new("mirror-discarded").with_rel(rel));
        Ok(())
    }

    pub fn rename_entry(&self, from: &str, to: &str) -> Result<RenameOutcome, IpcError> {
        let report = files::rename(&self.vault, from, to).map_err(IpcError::from)?;
        // Both names matter to the tree: what moved, and whatever it left behind in the index.
        // The scanned count goes in the log because issue #8 is right that nobody has measured this against a
        // vault with thousands of notes, and "renaming feels slow" is not something a log can answer without it.
        self.local(
            LocalRecord::new("renamed")
                .with_rel(to)
                .with_detail(format!("from {from}; scanned {} notes", report.scanned_notes)),
        );
        self.queue.note_saved(to);
        // The new name is owed an embed; the *old* one needs the folder walked, or np keeps answering for a
        // path that is no longer there. A move is not a deletion — np reports `moved` and relinks the row.
        self.queue.paths_changed();
        self.history.touch();
        Ok(RenameOutcome { incoming_links: report.incoming_links.into_iter().map(LinkRefDto::from).collect() })
    }

    /// Move a file or folder without renaming it into a different name — §9's context menu offers both,
    /// and they are the same operation with different words in the dialog.
    pub fn move_entry(&self, from: &str, to: &str) -> Result<(), IpcError> {
        files::move_entry(&self.vault, from, to).map_err(IpcError::from)?;
        self.local(LocalRecord::new("moved").with_rel(to).with_detail(format!("from {from}")));
        self.queue.note_saved(to);
        self.queue.paths_changed();
        self.history.touch();
        Ok(())
    }

    /// Out of the vault and into a trash somebody can open. The sentence names which one, because "I
    /// deleted it" and "Jott put it where you can get it back" are different promises.
    pub fn delete_entry(&self, rel: &str) -> Result<String, IpcError> {
        // The sentence names where the note went — and when the operating system refused to take it, why. It goes
        // in the log too: a deletion with no record of a deletion is the "my note vanished" report by definition.
        let where_it_went = files::delete_to_trash(&self.vault, rel).map_err(IpcError::from)?.sentence();
        self.local(LocalRecord::new("deleted").with_rel(rel).with_detail(&where_it_went));
        // Background, deliberately: the reply above is about the file, and it must arrive whether or not np
        // is running. Without this the note stays in search results until some later save walks the folder —
        // which is the "I deleted it and it is still in my list of found files" report.
        self.queue.paths_changed();
        self.history.touch();
        Ok(where_it_went)
    }

    /// Content search. Reader connection, so it answers while an embed is running — §18.1 measured
    /// 102.1 s for a search queued behind an embed on one connection, and a frozen overlay is the whole
    /// reason there are two connections.
    /// Content search. `prefix` is the window's "match word beginnings" toggle (note-processor#6): off unless asked,
    /// because a vault full of identifiers does not want `grand` reporting *grandmother* unbidden — and when it is on,
    /// np says which words it widened so the header can name them.
    ///
    /// `mode` is the window's *how search matches* choice (`keyword`, `hybrid`, `semantic`). It arrives as a label
    /// and is checked here rather than in the shell, so that the verdict lives with the code that has to honour it —
    /// and so an unknown one is refused before anything reaches np instead of becoming a hybrid search nobody asked
    /// for. note-processor#11 is why `semantic` needs care on the way back: with no vectors it answers `result: null`,
    /// which is why the panel only offers that mode where vectors are known to exist.
    ///
    /// `rerank` asks np 0.7.0's ranking model to reorder the top of the list (F51). np refuses an explicit request it
    /// cannot honour — the model not downloaded yet, or bytes that fail their check — and that refusal is not a
    /// reason to show no results: the search is asked again without the stage, and the answer says why it was not
    /// reranked in np's own sentence.
    pub async fn search(
        &self,
        query: &str,
        limit: u8,
        prefix: bool,
        mode: &str,
        rerank: bool,
    ) -> Result<SearchResults, IpcError> {
        let mode = crate::np::Mode::from_label(mode).ok_or_else(|| IpcError::bad_mode(mode))?;
        self.search_np(query, limit, prefix, mode, rerank, crate::np::client::deadline_for("search"))
            .await
            .map_err(|fault| IpcError::np_fault(&fault))
    }

    /// How far np has got with this folder, for the chat's `index_status`: the notes by what np has done with them,
    /// what the queue still holds, and whether the two models are there. Every number is Jott's own record or
    /// np's answer; nothing is estimated.
    pub async fn index_facts(&self) -> Result<serde_json::Value, IpcError> {
        let listing = self.listing()?;
        let (mut notes, mut embedded, mut keyword_only, mut waiting, mut refused) = (0u64, 0u64, 0u64, 0u64, 0u64);
        for node in listing.nodes.iter().filter(|n| n.kind == EntryKind::Note) {
            notes += 1;
            match node.state {
                Some(StampState::Embedded) => embedded += 1,
                Some(StampState::Indexed) => keyword_only += 1,
                Some(StampState::Refused(_)) => refused += 1,
                Some(StampState::Waiting) | None => waiting += 1,
            }
        }
        let queue = self.queue.report().await;
        let embeddings = match (self.queue.remote(), self.queue.consent()) {
            (crate::ingest::queue::RemoteGate::Allowed, _) => "on: an embedding server",
            (crate::ingest::queue::RemoteGate::Held { .. }, _) => {
                "off: this folder has not been allowed to use the embedding server"
            }
            (_, crate::vault::store::Consent::Granted) => "on",
            (_, crate::vault::store::Consent::Declined) => "off: the person declined",
            (_, crate::vault::store::Consent::Undecided) => "off: not set up yet",
        };
        let reranker = self.reranker_status().await;
        let ranking_model = match (reranker.supported, reranker.present) {
            (false, _) => "not available in this np",
            (true, Some(true)) => "ready",
            (true, Some(false)) => "not downloaded",
            (true, None) => "unknown",
        };
        let mut facts = serde_json::json!({
            "notes": notes,
            "embedded": embedded,
            "keywordOnly": keyword_only,
            "notYetIndexed": waiting,
            "refused": refused,
            "queuedForNp": queue.waiting,
            "heldUntilEmbeddingsAreAllowed": queue.held_for_consent,
            "embeddings": embeddings,
            "rankingModel": ranking_model,
        });
        if let Some(backoff) = queue.backoff {
            facts["paused"] = serde_json::json!(backoff);
        }
        Ok(facts)
    }

    /// Does this np keep tasks? The chat offers `open_tasks` only then.
    pub fn keeps_tasks(&self) -> bool {
        self.pool.info().methods.iter().any(|m| m == "items.list")
    }

    /// A search for the chat. It waits longer than the search box, because a model told "np was slow" can only give
    /// up on the question; and a reranked search that runs out of time is asked once more without the reranker,
    /// which is the stage most likely to be slow on a computer without a GPU.
    pub async fn search_for_chat(&self, query: &str, limit: u8, mode: &str, rerank: bool) -> Result<SearchResults, IpcError> {
        let mode = crate::np::Mode::from_label(mode).ok_or_else(|| IpcError::bad_mode(mode))?;
        let wait = Some(Self::CHAT_SEARCH_DEADLINE);
        match self.search_np(query, limit, false, mode, rerank, wait).await {
            Err(fault) if rerank && crate::np::client::is_timeout(&fault) => {
                let mut again =
                    self.search_np(query, limit, false, mode, false, wait).await.map_err(|f| IpcError::np_fault(&f))?;
                again.rerank = Some(RerankDto {
                    ran: false,
                    reason: Some("timeout".to_string()),
                    notice: Some(format!("{}; searched again without reranking", fault.message)),
                    candidates: 0,
                });
                Ok(again)
            }
            Err(fault) if crate::np::client::is_timeout(&fault) => {
                let mut error = IpcError::np_fault(&fault);
                error.message.push_str(". np may still be loading a model; try again in a moment");
                Err(error)
            }
            other => other.map_err(|fault| IpcError::np_fault(&fault)),
        }
    }

    /// The chat's patience with one search. The search box keeps np's own 60 s.
    pub const CHAT_SEARCH_DEADLINE: std::time::Duration = std::time::Duration::from_secs(180);

    /// Start the search connection and let np load what a search needs, while the person is still typing their
    /// first question. The answer is not wanted; a failure here is the first real search's to report.
    pub async fn warm_search(&self) {
        let _ = self
            .search_np("warm", 1, false, crate::np::Mode::Hybrid, false, Some(Self::CHAT_SEARCH_DEADLINE))
            .await;
    }

    async fn search_np(
        &self,
        query: &str,
        limit: u8,
        prefix: bool,
        mode: crate::np::Mode,
        rerank: bool,
        deadline: Option<std::time::Duration>,
    ) -> Result<SearchResults, crate::np::NpFault> {
        let started = std::time::Instant::now();
        let mut declined: Option<String> = None;
        // A folder that has not been allowed to use the embedding server must not send it the query either.
        let held = matches!(self.queue.remote(), crate::ingest::queue::RemoteGate::Held { .. });
        let mode = if held { crate::np::Mode::Keyword } else { mode };
        let mut answer = self.pool.search_within(&self.vault, query, limit, prefix, mode, rerank, deadline).await;
        if let Err(fault) = &answer {
            if rerank && crate::np::rerank::is_rerank_refusal(fault.code, &fault.message) {
                self.record_fault("search", started.elapsed(), fault.code, &fault.message);
                declined = Some(fault.message.clone());
                answer = self.pool.search_within(&self.vault, query, limit, prefix, mode, false, deadline).await;
            }
        }
        let answer = answer.inspect_err(|fault| {
            self.record_fault("search", started.elapsed(), fault.code, &fault.message);
        })?;
        // `offline` is its own outcome here: §4 wants a degraded answer visible, and a log that calls a
        // keyword-only search "applied" hides the one thing worth knowing about it.
        self.record("search", started.elapsed(), if answer.offline { "offline" } else { "applied" });
        let rerank = match declined {
            Some(sentence) => Some(RerankDto {
                ran: false,
                reason: Some("unavailable".to_string()),
                notice: Some(sentence),
                candidates: 0,
            }),
            None => answer.rerank.map(|report| RerankDto {
                ran: report.ran,
                reason: report.reason,
                notice: report.note,
                candidates: report.candidates,
            }),
        };
        Ok(SearchResults {
            hits: answer.hits.into_iter().map(HitDto::from).collect(),
            // np's own word for which half answered (§18.11), not a translation of it.
            mode: answer.mode.label().to_string(),
            vectors: answer.vectors,
            offline: answer.offline,
            reason: answer.reason,
            indexed: answer.indexed,
            keyword_used: answer.keyword_used,
            semantic_used: answer.semantic_used,
            notice: if held {
                Some("Searched by words only: this folder has not been allowed to use the embedding server.".to_string())
            } else {
                answer.note
            },
            prefix_used: answer.prefix_used,
            prefix_terms: answer.prefix_terms,
            rerank,
        })
    }

    /// The `[embed]` escape hatch and "ingest everything waiting" (§11): the same queue, run now.
    /// "Index now" and `[embed]`: every note in the vault, not only the ones this run of the window saved.
    ///
    /// It used to flush whatever was pending, which meant that on a folder nobody had typed into it did
    /// nothing at all — np scans the whole workspace whenever *any* note triggers it, but Jott's stamps are
    /// per note, so every other row went on reading "not indexed yet" under a status line saying the pass was
    /// done. A button with a label that promises the vault has to mean the vault.
    pub fn ingest_all(&self) {
        let mut queued = 0usize;
        if let Ok(notes) = walk::note_rels(&self.vault) {
            for rel in notes {
                self.queue.note_saved(&rel);
                queued += 1;
            }
        }
        self.local(LocalRecord::new("index-now").with_detail(format!("{queued} notes queued")));
        self.queue.flush_now();
    }

    /// Whether embeddings are still something to *offer* — see [`IngestQueue::offer`]. The window asks this
    /// when it wants to put a "Set up embeddings" control somewhere findable after an earlier no.
    pub async fn embeddings_offer(&self) -> Option<crate::ingest::queue::ConsentOffer> {
        self.queue.offer().await
    }

    /// The consent prompt's two buttons. Writing the decision into np's config is the queue's job (§11);
    /// remembering it across launches is the registry's, and the shell does that beside this call.
    /// The consent card's facts, read from np's config at the moment the window asks. Synchronous on purpose: a
    /// card that needs a round trip to np would be a card that can fail while np is busy indexing.
    pub fn embeddings_help(&self) -> ConsentHelp {
        use crate::ingest::consent::{builtin_default_model, embedding_provider_named, gap_lines, settings_gap, SettingsGap};
        let path = self.np_config.as_deref();
        // The id the lines will name: whatever np's config already points at, else this build's built-in default —
        // never a placeholder a person cannot paste. `embedding_model_named` only answers when a provider is named
        // too, which is exactly np's own rule about reading the key.
        let quoted = path.and_then(crate::ingest::consent::embedding_model_named);
        let model_id = quoted.clone().or_else(|| Some(builtin_default_model().id.to_string()));
        let gap = settings_gap(path, quoted.as_deref());
        ConsentHelp {
            gap: match gap {
                SettingsGap::ProviderMissing => "providerMissing",
                SettingsGap::ModelMissing => "modelMissing",
                SettingsGap::ProviderOther { .. } => "providerOther",
                SettingsGap::ConfigUnreadable => "configUnreadable",
                SettingsGap::Ready => "ready",
            }
            .to_string(),
            provider: path.and_then(embedding_provider_named),
            lines_to_add: gap_lines(&gap, quoted.as_deref()),
            model_id,
            config_path: self.np_config.clone(),
            // `false` here would be a statement about someone's file. A file that will not parse makes no statement at
            // all, so the wire says nothing (`null`) and the card says it cannot read the file — which is also what
            // np itself answers, in its own words, with a line number.
            auto_fetch: path
                .filter(|path| path.exists() && !crate::ingest::consent::consent_file_is_unreadable(path))
                .map(crate::ingest::consent::auto_fetch_allowed),
        }
    }

    /// The model dot's facts. Configured-or-not is read from np's settings file without a round trip; whether the
    /// bytes are on disk can only come from `models.list`, and that goes to the pool's *reader* — a status light that
    /// had to queue behind a running embed would sit grey through the whole download, which is exactly the moment
    /// someone is watching it.
    pub async fn embeddings_status(&self) -> EmbeddingsStatus {
        use crate::ingest::consent::{consent_file_is_unreadable, embedding_model_named, embedding_provider_named};
        let path = self.np_config.as_deref();
        // The file's *state* before its contents. A TOML that fails to parse names no provider and proves nothing about
        // a model, and asking np would spend a child to build an answer out of nothing.
        let unreadable = path.map(consent_file_is_unreadable).unwrap_or(false);
        if unreadable {
            return EmbeddingsStatus {
                provider: None,
                // Nothing was asked of np, so nothing is known about a download. Not "no download": nobody spoke.
                downloading: None,
                model_id: None,
                present: None,
                bytes_total: None,
                config_unreadable: true,
                models_dir_error: None,
            };
        }
        let provider = path.and_then(embedding_provider_named);
        // `"none"` is what `embeddings.disable` writes, and it means off. Anything else names a provider, which is the
        // only reason to ask np about a model at all — an unconfigured folder must not wake a second child for a dot.
        if !provider.as_deref().is_some_and(|named| !named.eq_ignore_ascii_case("none")) {
            return EmbeddingsStatus {
                provider,
                downloading: None,
                model_id: None,
                present: None,
                bytes_total: None,
                config_unreadable: false,
                models_dir_error: None,
            };
        }
        let configured_model = path.and_then(embedding_model_named);
        let started = std::time::Instant::now();
        let listing = match self.pool.reader().await {
            Ok(reader) => match crate::np::methods::models_list(&reader, &self.vault).await {
                Ok(listing) => Some(listing),
                Err(fault) => {
                    // The dot goes grey-and-honest either way, but the drawer should still be able to say *why* it
                    // cannot answer: this light is the one people trust to mean "nothing is happening".
                    self.record_fault("models.list", started.elapsed(), fault.code, &fault.message);
                    None
                }
            },
            Err(_) => None,
        };
        let Some(listing) = listing else {
            // Nobody answered. The settings file still says which model this folder points at, so that half is kept
            // and the two halves that need np stay `None`.
            return EmbeddingsStatus {
                provider,
                downloading: None,
                model_id: configured_model,
                present: None,
                bytes_total: None,
                config_unreadable: false,
                models_dir_error: None,
            };
        };
        let model_id = configured_model.or_else(|| match listing.pinned.as_slice() {
            [only] => Some(only.id.clone()),
            // Several pinned and none named is np's table, not Jott's guess — the same refusal the consent gate made
            // when it would not promise 310 MB for what might be an 865 MB download.
            _ => None,
        });
        let models_dir_error = listing.models_dir_error.clone();
        let present = model_id
            .as_deref()
            // An unreadable models directory is not evidence of absence: `artifact_present` says "no" because a
            // consent gate must fail closed, and a light has no business inheriting that caution as a fact.
            .filter(|_| models_dir_error.is_none())
            .map(|id| listing.artifact_present(id));
        // Deliberately no `or_else(only_price)`: once a model is named, "the table's one entry" can only be another
        // model's price, and 309855456 bytes attached to the wrong file is a number Jott made up.
        let bytes_total = model_id.as_deref().and_then(|id| listing.price_of(id));
        // np's own marker, chosen for steadiness rather than recency: the same download keeps the same words
        // between polls instead of naming whichever member was written last.
        let downloading = listing.download().map(|f| Downloading {
            model_id: f.id,
            bytes_done: f.bytes_done,
            bytes_total: f.bytes_total,
        });
        EmbeddingsStatus {
            provider,
            downloading,
            model_id,
            present,
            bytes_total,
            config_unreadable: false,
            models_dir_error,
        }
    }

    /// The ranking model's standing for this folder (np 0.7.0, F51): whether this np can rerank at all, whether the
    /// bytes are on disk, what Jott is doing about them, and what a person needs to fetch them by hand.
    ///
    /// Asked of `models.list` on the reader, like the model dot — never by trying a reranked search.
    pub async fn reranker_status(&self) -> RerankerStatus {
        let info = self.pool.info();
        let supported = crate::np::rerank::supports_rerank(info);
        let (busy, error) = {
            let job = guarded(&self.reranker_job);
            (job.busy.map(str::to_string), job.error.clone())
        };
        let mut status = RerankerStatus {
            supported,
            np_version: info.version.clone(),
            model_id: crate::np::rerank::RERANKER_ID.to_string(),
            present: None,
            state: None,
            downloading: None,
            busy,
            error,
            manual: ManualDownloadDto::pinned(),
            top_n: self.np_config.as_deref().and_then(crate::ingest::consent::rerank_top_n),
            top_n_default: RERANK_TOP_N_DEFAULT,
            config_path: self.np_config.clone(),
        };
        if !supported {
            return status;
        }
        let started = std::time::Instant::now();
        match self.pool.models_list(&self.vault).await {
            Ok(listing) => {
                if let Some(reranker) = &listing.reranker {
                    status.present = Some(reranker.present());
                    status.state = Some(reranker.state.clone());
                }
                status.downloading = listing.reranker_download().map(|f| Downloading {
                    model_id: f.id,
                    bytes_done: f.bytes_done,
                    bytes_total: f.bytes_total,
                });
            }
            Err(fault) => self.record_fault("models.list", started.elapsed(), fault.code, &fault.message),
        }
        status
    }

    /// Make sure the ranking model is on disk: start `np models fetch` when np says it is not, and do nothing when it
    /// is, when this np cannot rerank, or when a download is already running. The window calls this when a folder
    /// opens with reranking on, and again from its *Try again* button; it answers at once and the download runs on.
    pub async fn prepare_reranker(self: &Arc<Self>) -> RerankerStatus {
        let status = self.reranker_status().await;
        // A marker this vault's own interrupted fetch left behind is not a download in progress — and it is the one
        // marker Jott may discard, because it knows the process that wrote it is gone.
        let ours_stale = self.reranker_interrupted_flag().exists();
        let someone_fetching = status.downloading.is_some() && !ours_stale;
        if !status.supported || status.busy.is_some() || status.present != Some(false) || someone_fetching {
            return status;
        }
        self.start_reranker_fetch(ours_stale);
        self.reranker_status().await
    }

    fn start_reranker_fetch(self: &Arc<Self>, discard_marker: bool) {
        let mut job = guarded(&self.reranker_job);
        if job.busy.is_some() {
            return;
        }
        job.busy = Some("fetching");
        job.error = None;
        self.local(LocalRecord::new("reranker-fetch").with_detail(if discard_marker {
            "started, discarding the marker Jott's interrupted fetch left"
        } else {
            "started"
        }));
        let np = self.pool.binary().to_path_buf();
        let vault = self.vault.clone();
        let flag = self.reranker_interrupted_flag();
        let slot = self.reranker_job.clone();
        let session = Arc::downgrade(self);
        job.task = Some(tokio::spawn(async move {
            let started = std::time::Instant::now();
            let outcome = crate::np::rerank::fetch(&np, &vault, discard_marker).await;
            // np removes its own marker on every way out of a fetch that ran to an end, so there is nothing stale left.
            let _ = std::fs::remove_file(&flag);
            {
                let mut job = guarded(&slot);
                job.busy = None;
                job.task = None;
                job.error = outcome.clone().err();
            }
            if let Some(session) = session.upgrade() {
                let detail = match &outcome {
                    Ok(()) => format!("finished in {} s", started.elapsed().as_secs()),
                    Err(_) => "failed".to_string(),
                };
                session.local_record(LocalRecord::new("reranker-fetch").with_detail(detail), outcome.err());
            }
        }));
    }

    /// Install a ranking model the person downloaded themselves. np copies the file and refuses it unless it hashes
    /// to the pinned digest, so a wrong or truncated download is np's to reject, in its own words.
    pub async fn install_reranker(self: &Arc<Self>, file: &Path) -> RerankerStatus {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let started = {
            let mut job = guarded(&self.reranker_job);
            if job.busy.is_some() {
                false
            } else {
                job.busy = Some("installing");
                job.error = None;
                let np = self.pool.binary().to_path_buf();
                let vault = self.vault.clone();
                let file = file.to_path_buf();
                let slot = self.reranker_job.clone();
                // A task of its own rather than inline: a window that stops waiting must not leave the job marked busy.
                job.task = Some(tokio::spawn(async move {
                    let outcome = crate::np::rerank::install(&np, &vault, &file).await;
                    {
                        let mut job = guarded(&slot);
                        job.busy = None;
                        job.task = None;
                        job.error = outcome.clone().err();
                    }
                    let _ = tx.send(outcome);
                }));
                true
            }
        };
        if !started {
            return self.reranker_status().await;
        }
        let outcome = rx.await.unwrap_or_else(|_| Err("the install was stopped before it finished".to_string()));
        let detail = if outcome.is_ok() { "installed from a file the person chose" } else { "refused" };
        self.local_record(LocalRecord::new("reranker-install").with_detail(detail), outcome.err());
        if guarded(&self.reranker_job).error.is_none() {
            // A finished install makes any marker an earlier interrupted fetch left behind irrelevant to Jott.
            let _ = std::fs::remove_file(self.reranker_interrupted_flag());
        }
        self.reranker_status().await
    }

    /// How many top results the ranking model reorders: np's `[search] rerank_top_n`, written into np's own config,
    /// which np re-reads per request — the next search uses it, no restart.
    pub fn set_rerank_top_n(&self, n: i64) -> Result<(), IpcError> {
        let Some(path) = self.np_config.as_deref() else {
            return Err(IpcError {
                kind: ErrorKind::Io,
                message: "Jott could not work out where note-processor keeps its settings, so it has nowhere to write rerank_top_n".into(),
            });
        };
        crate::ingest::consent::set_rerank_top_n(path, n)
            .map_err(|why| IpcError { kind: ErrorKind::Io, message: why.to_string() })?;
        self.local(LocalRecord::new("settings").with_detail(format!("writes search.rerank_top_n = {n} → {}", path.display())));
        Ok(())
    }

    /// The embedding model as Settings → Models shows it: which model, whether its bytes are here, a download in
    /// progress, and whether embeddings are switched on for this folder. Asks np even when embeddings are off,
    /// because "downloaded but not switched on yet" is exactly the state a download button leaves behind.
    pub async fn embedding_model(&self) -> EmbeddingModelStatus {
        let model_id = self
            .embeddings_help()
            .model_id
            .unwrap_or_else(|| crate::ingest::consent::builtin_default_model().id.to_string());
        let provider = self.np_config.as_deref().and_then(crate::ingest::consent::embedding_provider_named);
        let configured = provider.as_deref().is_some_and(|p| !p.eq_ignore_ascii_case("none"));
        let external = provider.as_deref() == Some("openai-compatible");
        let (busy, error) = {
            let job = guarded(&self.embedding_job);
            (job.busy.map(str::to_string), job.error.clone())
        };
        let mut status = EmbeddingModelStatus {
            bytes_total: crate::ingest::consent::builtin_default_model().bytes.filter(|_| {
                model_id == crate::ingest::consent::builtin_default_model().id
            }),
            model_id,
            present: None,
            downloading: None,
            busy,
            error,
            enabled: self.queue.consent() == Consent::Granted && configured,
            external,
        };
        if external {
            return status;
        }
        let started = std::time::Instant::now();
        match self.pool.models_list(&self.vault).await {
            Ok(listing) => {
                status.present = Some(listing.artifact_present(&status.model_id));
                status.bytes_total = listing.price_of(&status.model_id).or(status.bytes_total);
                status.downloading = listing.download().filter(|f| f.id == status.model_id).map(|f| Downloading {
                    model_id: f.id,
                    bytes_done: f.bytes_done,
                    bytes_total: f.bytes_total,
                });
            }
            Err(fault) => self.record_fault("models.list", started.elapsed(), fault.code, &fault.message),
        }
        status
    }

    /// Settings → Models' Download button for the embedding model. Starts `np models fetch` and answers at once; the
    /// window follows the download through [`Self::embedding_model`] and switches embeddings on when it lands.
    pub async fn download_embedding_model(self: &Arc<Self>) -> EmbeddingModelStatus {
        let status = self.embedding_model().await;
        if status.external || status.busy.is_some() || status.present == Some(true) {
            return status;
        }
        let discard = self.embedding_interrupted_flag().exists();
        if status.downloading.is_some() && !discard {
            return status;
        }
        {
            let mut job = guarded(&self.embedding_job);
            if job.busy.is_some() {
                return status;
            }
            job.busy = Some("fetching");
            job.error = None;
            self.local(LocalRecord::new("embedding-fetch").with_detail("started from Settings"));
            let np = self.pool.binary().to_path_buf();
            let vault = self.vault.clone();
            let flag = self.embedding_interrupted_flag();
            let slot = self.embedding_job.clone();
            let session = Arc::downgrade(self);
            let id = status.model_id.clone();
            job.task = Some(tokio::spawn(async move {
                let started = std::time::Instant::now();
                let outcome = crate::np::rerank::fetch_embedding(&np, &vault, &id, discard).await;
                let _ = std::fs::remove_file(&flag);
                {
                    let mut job = guarded(&slot);
                    job.busy = None;
                    job.task = None;
                    job.error = outcome.clone().err();
                }
                if let Some(session) = session.upgrade() {
                    let detail = match &outcome {
                        Ok(()) => format!("finished in {} s", started.elapsed().as_secs()),
                        Err(_) => "failed".to_string(),
                    };
                    session.local_record(LocalRecord::new("embedding-fetch").with_detail(detail), outcome.err());
                }
            }));
        }
        self.embedding_model().await
    }

    /// Give this session Jott's embedding server settings, and tell np and the queue what they mean for this folder.
    pub async fn attach_embed_server(&self, server: Arc<crate::embed_server::EmbedServer>) {
        *guarded(&self.embed_server) = Some(server);
        self.refresh_remote().await;
    }

    /// Decide, from np's config and Jott's server settings, whether this folder embeds locally, with the server, or
    /// not at all until somebody allows it; then tell the pool (which variables np children get) and the queue
    /// (whether owed work runs). Called whenever any of those three facts may have moved.
    pub async fn refresh_remote(&self) {
        use crate::ingest::queue::RemoteGate;
        let server = guarded(&self.embed_server).clone();
        let (gate, env) = if !server_named(self.np_config.as_deref()) {
            (RemoteGate::Local, crate::np::client::NpEnv::default())
        } else {
            match server {
                Some(s) if s.np_settings().is_some() && s.allowed(&self.vault) => (RemoteGate::Allowed, s.env_for(&self.vault)),
                Some(s) => {
                    let host = s.np_settings().and_then(|_| s.host());
                    let place = host.as_deref().map(crate::chat::place);
                    (RemoteGate::Held { host, place }, crate::np::client::NpEnv::default())
                }
                None => (RemoteGate::Held { host: None, place: None }, crate::np::client::NpEnv::default()),
            }
        };
        if self.pool.set_env(env).await {
            self.local(LocalRecord::new("embed-server").with_detail(match &gate {
                RemoteGate::Allowed => "np restarted with the embedding server's address".to_string(),
                _ => "np restarted without the embedding server's address".to_string(),
            }));
        }
        self.queue.set_remote(gate);
    }

    /// Does this np take vectors from a server? np 0.10.0 added the provider without a new method, so the version
    /// is the only sign.
    pub fn np_takes_embed_server(&self) -> bool {
        crate::np::handshake::check_version(&self.pool.info().version).is_ok_and(|v| v >= (0, 10, 0))
    }

    /// Settings → Models' *Use this server* and *Stop using it*. On: np's `embeddings.enable` with the server's model,
    /// width and prefixes. Off: back to the local model when its bytes are here, embeddings off otherwise.
    pub async fn use_embed_server(&self, on: bool) -> Result<(), IpcError> {
        if on && !self.np_takes_embed_server() {
            return Err(IpcError {
                kind: ErrorKind::NpTooOld,
                message: format!(
                    "np {} cannot take vectors from a server. Jott needs np 0.10.0 or newer for that.",
                    self.pool.info().version
                ),
            });
        }
        let server = guarded(&self.embed_server).clone();
        let started = std::time::Instant::now();
        let writer = self.pool.writer().await.map_err(|e| IpcError { kind: ErrorKind::NpGone, message: e.to_string() })?;
        let answer = if on {
            let Some(settings) = server.as_ref().and_then(|s| s.np_settings()) else {
                return Err(IpcError {
                    kind: ErrorKind::Io,
                    message: "Set the server's address, model and width before using it.".to_string(),
                });
            };
            crate::np::methods::embeddings_enable_server(&writer, &settings).await
        } else {
            let local = crate::ingest::consent::builtin_default_model().id;
            let present = self.pool.models_list(&self.vault).await.is_ok_and(|l| l.artifact_present(local));
            if present {
                crate::np::methods::embeddings_enable(&writer, local).await
            } else {
                crate::np::methods::embeddings_disable(&writer).await
            }
        };
        match &answer {
            Ok(_) => self.record("embeddings.enable", started.elapsed(), "applied"),
            Err(fault) => self.record_fault("embeddings.enable", started.elapsed(), fault.code, &fault.message),
        }
        answer.map_err(|fault| IpcError::np_fault(&fault))?;
        self.local(LocalRecord::new("embed-server").with_detail(if on { "in use" } else { "no longer in use" }));
        self.refresh_remote().await;
        // Another model means another vector space: every note is owed again, and the queue decides whether that work
        // goes to the server, waits for this folder's answer, or runs here.
        let forgotten = {
            let mut stamps = guarded(&self.stamps);
            let forgotten = stamps.forget_embedded();
            let _ = stamps.save();
            forgotten
        };
        self.local(LocalRecord::new("embed-server").with_detail(format!("{forgotten} notes to embed again")));
        self.ingest_all();
        Ok(())
    }

    /// The consent card's *Allow*: note text from this folder may go to the server's host. Owed work starts at once.
    pub async fn allow_embed_server(&self) -> Result<(), IpcError> {
        let Some(server) = guarded(&self.embed_server).clone() else {
            return Err(IpcError { kind: ErrorKind::Io, message: "No embedding server is set up.".to_string() });
        };
        server.allow(&self.vault).map_err(|f| IpcError { kind: ErrorKind::Io, message: f.message })?;
        self.local(LocalRecord::new("embed-server").with_detail(format!("allowed for {}", server.host().unwrap_or_default())));
        self.refresh_remote().await;
        Ok(())
    }

    /// The embedding server row, with what it means for the open folder.
    pub fn embed_server_view(&self) -> Option<EmbedServerView> {
        let server = guarded(&self.embed_server).clone()?;
        Some(EmbedServerView {
            status: server.status(),
            in_use: server_named(self.np_config.as_deref()),
            allowed_here: server.allowed(&self.vault),
            np_supports: self.np_takes_embed_server(),
        })
    }

    /// Settings → Models' Cancel button: stop whichever download Jott started for `which` (`embedding` or `reranker`).
    pub fn cancel_model_download(&self, which: &str) {
        match which {
            "embedding" => self.stop_embedding_job(),
            "reranker" => self.stop_reranker_job(),
            _ => {}
        }
    }

    fn embedding_interrupted_flag(&self) -> PathBuf {
        self.data
            .join("state")
            .join(crate::vault::stamps::workspace_key(&self.vault))
            .join("embedding-fetch-interrupted")
    }

    fn stop_embedding_job(&self) {
        let mut job = guarded(&self.embedding_job);
        let Some(task) = job.task.take() else { return };
        job.busy = None;
        drop(job);
        if task.is_finished() {
            return;
        }
        task.abort();
        let flag = self.embedding_interrupted_flag();
        if let Some(parent) = flag.parent() {
            let _ = crate::app_paths::create_private_dir_all(parent);
        }
        let _ = std::fs::write(&flag, b"");
        self.local(LocalRecord::new("embedding-fetch").with_detail("stopped; starts from the beginning next time"));
    }

    /// Where Jott notes that it stopped its own reranker download, so the next open can discard np's stale marker.
    fn reranker_interrupted_flag(&self) -> PathBuf {
        self.data
            .join("state")
            .join(crate::vault::stamps::workspace_key(&self.vault))
            .join("reranker-fetch-interrupted")
    }

    /// Stop Jott's own reranker download, if one runs. Killing np mid-fetch leaves its marker behind (np never
    /// expires one by clock), so Jott writes down that it was the one who stopped it.
    fn stop_reranker_job(&self) {
        let mut job = guarded(&self.reranker_job);
        let Some(task) = job.task.take() else { return };
        let fetching = job.busy == Some("fetching");
        job.busy = None;
        drop(job);
        if task.is_finished() {
            return;
        }
        task.abort();
        if fetching {
            let flag = self.reranker_interrupted_flag();
            if let Some(parent) = flag.parent() {
                let _ = crate::app_paths::create_private_dir_all(parent);
            }
            let _ = std::fs::write(&flag, b"");
            self.local(LocalRecord::new("reranker-fetch").with_detail("stopped by closing the folder; resumes from the start next time"));
        }
    }

    /// The consent prompt's two buttons, taken to np over the pipe.
    ///
    /// np opens and closes its own door (`embeddings.enable` / `embeddings.disable`, note-processor#7); Jott writes
    /// the one key that is its own business, `[models] auto_fetch`, and reports what actually happened to it. The
    /// log line names the keys and the files and never a model id — a settings decision has to be auditable from
    /// those two facts alone.
    pub async fn answer_consent(&self, granted: bool) -> crate::ingest::consent::ConsentReceipt {
        use crate::ingest::consent::{answer_consent as record, answer_without_np, AutoFetch};
        // The same id the card is naming, read the same way, so a person clicking a button about one model cannot
        // have a different one enabled behind their back.
        let model = self
            .embeddings_help()
            .model_id
            .unwrap_or_else(|| crate::ingest::consent::builtin_default_model().id.to_string());

        let receipt = match self.pool.writer().await {
            Ok(client) => record(&client, self.np_config.as_deref(), granted, &model).await,
            // No child to ask. np's words do not exist, so the receipt says that — and a *no* still gets its
            // guardrail, because writing our own key needs nothing from the process that failed to start.
            Err(why) => answer_without_np(self.np_config.as_deref(), granted, why.to_string()),
        };

        let answer = if granted { "granted" } else { "declined" };
        // Which door was knocked on is the one fact that tells an audit "allowed" from "revoked", and no key name
        // carries it.
        let method = if granted { "embeddings.enable" } else { "embeddings.disable" };
        let mut detail = format!("{answer} · called {method}");
        // What happened to Jott's key comes from the receipt, never from what the button meant. This used to say
        // "wrote models.auto_fetch = false anyway" for every declined answer np refused — including the ones where
        // the write itself failed, which is a sentence about something that did not happen.
        let key = match &receipt.auto_fetch {
            AutoFetch::Written => format!("writes models.auto_fetch = {granted}"),
            AutoFetch::Untouched => "models.auto_fetch left as it was".to_string(),
            AutoFetch::NoConfigPath => "wrote no models.auto_fetch: no np config path was found".to_string(),
            AutoFetch::Failed { sentence } => format!("could not write models.auto_fetch: {sentence}"),
        };
        detail.push_str(&format!(" · {key}"));
        if receipt.np_refused.is_some() {
            detail.push_str(" · note-processor refused (its words are on screen, not in this file)");
        } else {
            let moved = if receipt.changed.is_empty() {
                "nothing (already set)".to_string()
            } else {
                receipt.changed.join(", ")
            };
            let where_to = receipt
                .persisted_to
                .as_deref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "a file note-processor did not name".to_string());
            detail.push_str(&format!(" · note-processor wrote {moved} → {where_to}"));
        }
        // np's own sentence goes to the drawer row and nowhere else: it names the model ids this build can use, and
        // the journal is read by somebody else years later. The card quotes it byte for byte while it is on screen.
        self.local_record(LocalRecord::new("consent").with_detail(detail), receipt.np_refused.clone());

        // The queue's own switch flips last, and flips even when np refused: a person who was told no still
        // expects the window to stop asking, and the guardrail question is settled by the receipt above.
        self.queue.set_consent(if granted { Consent::Granted } else { Consent::Declined });
        receipt
    }

    /// Closing: finish what is in flight up to the queue's cap, then stop watching. Never waits for a
    /// model (§11).
    pub async fn close(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.stop_reranker_job();
        self.stop_embedding_job();
        if let Some(task) = guarded(&self.watch_task).take() {
            task.abort();
        }
        if let Some(task) = guarded(&self.history_task).take() {
            task.abort();
        }
        self.close_history().await;
        // The queue drains its own in-flight pass and closes the pool, at its cap (§11). Bounded here too,
        // because a window that cannot close is worse than one that closes while np finishes thinking.
        let queue = self.queue.clone();
        let _ = tokio::time::timeout(IngestQueue::DRAIN_CAP + Duration::from_millis(500), async move {
            queue.drain_now().await;
        })
        .await;
        // The queue only shuts the pool when it had something to drain, so a vault that was opened, looked at,
        // and closed — with one search, say — used to leave its np children alive holding the index open. On
        // Windows that is a locked workspace for the next np, and switching folders did it again each time.
        // Idempotent: if the drain already closed it, this asks nothing of anything.
        // Four seconds per child to be polite within. Two was not enough on a box doing everything at once:
        // `shutdown_within` has to win the stdin lock before it can say goodbye, and a reply still being processed
        // holds that lock — so under load a quit used to give up on asking and kill, which is exactly what §3's
        // Windows lock friction is about. Still bounded, and still nowhere near waiting for a model: the worst case
        // here is the queue's 5 s drain cap plus these 4 s, against the 15 s our own quit test says is too long.
        let _ = self.pool.close_within(Duration::from_secs(4)).await;
    }

    /// One line in the hand-off log. Same shape as the queue's: never questioned, never fatal.
    fn record(&self, method: &str, elapsed: std::time::Duration, outcome: &'static str) {
        let _ = guarded(&self.journal).clone().record(&RequestRecord::new(method, &self.vault, elapsed, outcome));
        // The same facts, for the window that is open now rather than the file a person sends later. One place
        // fills both, so they cannot drift into disagreeing about the same request (§11).
        self.trace.push(TraceEvent {
            at_ms: crate::diagnostics::now_ms(),
            kind: TraceKind::Request,
            method: Some(method.to_string()),
            outcome: Some(outcome),
            elapsed_ms: Some(elapsed.as_millis() as u64),
            detail: None,
        });
    }

    /// One line about what Jott did to a file, in the log and in the drawer.
    ///
    /// Both from one call so the two can never disagree about whether a save happened, and neither can fail the
    /// operation it describes: the log's own rule is that a diagnostic must not stop a save (§19).
    /// One line in the journal for a window that fell behind, so "the status line froze" has an answer in the file
    /// somebody sends me instead of only in the code.
    pub fn note_events_lagged(&self, missed: u64) {
        self.local(LocalRecord::new("events-lagged").with_detail(format!("window fell behind, {missed} rows dropped")));
    }

    fn local(&self, record: LocalRecord) {
        self.local_record(record, None);
    }

    /// As [`local`](Self::local), with one extra thing in the **drawer row** and not in the file: a sentence quoted
    /// from note-processor. The journal keeps its closed, content-free detail because somebody else reads it years
    /// later and np's sentences name model ids; the trace ring is memory for the person who is looking right now,
    /// and v0.0.11 promised them np's words byte for byte.
    fn local_record(&self, record: LocalRecord, np_sentence: Option<String>) {
        let _ = guarded(&self.journal).clone().record_local(&record);
        let mut detail = record.event.to_string();
        if let Some(rel) = &record.rel {
            detail.push(' ');
            detail.push_str(rel);
        }
        if let Some(more) = &record.detail {
            detail.push_str(" — ");
            detail.push_str(more);
        }
        if let Some(sentence) = np_sentence {
            // Quoted, so a reader can tell whose words these are.
            detail.push_str(&format!(" · “{sentence}”"));
        }
        self.trace.push(TraceEvent {
            at_ms: now_ms(),
            kind: TraceKind::File,
            method: None,
            outcome: None,
            elapsed_ms: None,
            detail: Some(detail),
        });
    }

    fn record_fault(&self, method: &str, elapsed: std::time::Duration, code: i32, message: &str) {
        let _ = guarded(&self.journal).clone().record(&RequestRecord::fault(
            method,
            &self.vault,
            elapsed,
            code as i64,
            message,
        ));
        self.trace.push(TraceEvent {
            at_ms: now_ms(),
            kind: TraceKind::Request,
            method: Some(method.to_string()),
            outcome: Some("fault"),
            elapsed_ms: Some(elapsed.as_millis() as u64),
            // np's sentence, unchanged. The row may be shortened for display; the value never is (§4).
            detail: Some(message.to_string()),
        });
    }

    fn write_result(&self, rel: &str) -> Result<WriteResult, IpcError> {
        let path = self.vault.join(rel);
        let bytes = std::fs::read(&path).map_err(|e| IpcError::io(rel, e))?;
        let mtime_ms = path.metadata().and_then(|m| m.modified()).ok().map(|w| to_millis(&w)).unwrap_or(0);
        Ok(WriteResult { hash: crate::hashes::sha256_hex(&bytes), mtime_ms })
    }
}

/// The daily loop (`docs/superpowers/specs/2026-11-30-daily-loop-design.md`): reading tasks from np, opening today's
/// file with what the last day left open, and ticking a box. Jott writes; np reads (note-processor ADR 0011).
impl VaultSession {
    /// The tasks np stored at its last scan, filtered (np 0.9.0). An older np answers `npTooOld`.
    pub async fn items(&self, query: ItemsQuery) -> Result<ItemsDto, IpcError> {
        let started = std::time::Instant::now();
        let filter = crate::np::ItemsFilter {
            state: query.state,
            since: query.since,
            until: query.until,
            prefix: query.prefix,
            exclude: query.exclude,
            anchor: query.anchor,
            limit: query.limit,
        };
        let answer = self.pool.items_list(&self.vault, &filter).await.map_err(|fault| {
            self.record_fault("items.list", started.elapsed(), fault.code, &fault.message);
            IpcError::np_fault(&fault)
        })?;
        self.record("items.list", started.elapsed(), "applied");
        Ok(ItemsDto {
            indexed: answer.indexed,
            total: answer.total,
            truncated: answer.truncated,
            items: answer.items.into_iter().map(ItemDto::from).collect(),
        })
    }

    /// Today's file, created on first open with the open tasks of the last day that has a daily note.
    ///
    /// `today` is the window's local date: the day a person means is the day on their clock, not the machine's UTC.
    /// When the file exists, nothing is written and nothing is asked. Otherwise np rescans first — so a note saved a
    /// moment ago is counted — then every open task of every daily note of the last earlier day is carried, in reading
    /// order. A carried task without an ID gets one, written onto its original line too, so original and copy are one
    /// task; a line that no longer says what np reported keeps its bytes, and its task is carried as a new one.
    pub async fn open_today(&self, today: &str) -> Result<TodayOutcome, IpcError> {
        if crate::daily::parse_day(today).is_none() {
            return Err(IpcError::io(today, "not a calendar day; Jott names daily notes YYYY-MM-DD"));
        }
        let rel = crate::daily::today_rel(today);
        let path = self.vault.join(&rel);
        if path.exists() {
            return Ok(TodayOutcome { rel, created: false, carried_from: None, carried: 0, tagged: 0, untagged: 0 });
        }

        let started = std::time::Instant::now();
        // A refused or locked scan is not a reason to refuse the day: np still answers from what it stored.
        let _ = self.pool.scan(&self.vault).await;
        self.record("scan", started.elapsed(), "applied");
        let answer = self.items(ItemsQuery::default()).await?;
        let items: Vec<crate::np::NpItem> = answer
            .items
            .into_iter()
            .map(|item| crate::np::NpItem {
                path: item.path,
                title: item.title,
                line: item.line,
                text: item.text,
                state: item.state,
                marker: None,
                anchor: item.anchor,
                depth: item.depth,
                parent_line: item.parent_line,
                date: item.date,
                date_source: item.date_source,
            })
            .collect();
        let mut taken: std::collections::HashSet<String> =
            items.iter().filter_map(|item| item.anchor.clone()).collect();
        let carried_from = crate::daily::last_day(&items, today);
        let mut carried = match &carried_from {
            Some(day) => crate::daily::carry(&items, day),
            None => Vec::new(),
        };

        // Mint and tag, one write per source note.
        let mut tagged = 0u64;
        let mut untagged = 0u64;
        let mut by_source: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
        for (index, task) in carried.iter_mut().enumerate() {
            if task.anchor.is_none() {
                let anchor = crate::daily::mint_anchor(&taken);
                taken.insert(anchor.clone());
                task.anchor = Some(anchor);
                by_source.entry(task.source.clone()).or_default().push(index);
            }
        }
        for (source, indexes) in by_source {
            let Ok(mut bytes) = files::read_note(&self.vault, &source) else {
                untagged += indexes.len() as u64;
                continue;
            };
            let mut changed = false;
            for index in indexes {
                let task = &carried[index];
                let anchor = task.anchor.as_deref().unwrap_or_default();
                match crate::daily::tag_line(&bytes, task.line, &task.text, anchor) {
                    Some(next) => {
                        bytes = next;
                        changed = true;
                        tagged += 1;
                    }
                    None => untagged += 1,
                }
            }
            if changed {
                if let Err(e) = files::write_note(&self.vault, &source, &bytes) {
                    self.local(LocalRecord::new("write-failed").with_rel(&source).with_detail(e.to_string()));
                    return Err(e.into());
                }
                self.local(LocalRecord::new("save").with_rel(&source).with_bytes(bytes.len() as u64));
                self.queue.note_saved(&source);
            }
        }

        let text = crate::daily::render_today(today, &carried)
            .ok_or_else(|| IpcError::io(&rel, "not a calendar day"))?;
        files::create_note(&self.vault, &rel).map_err(IpcError::from)?;
        if let Err(e) = files::write_note(&self.vault, &rel, text.as_bytes()) {
            self.local(LocalRecord::new("write-failed").with_rel(&rel).with_detail(e.to_string()));
            return Err(e.into());
        }
        self.local(LocalRecord::new("created").with_rel(&rel).with_bytes(text.len() as u64));
        self.queue.note_saved(&rel);
        self.history.touch();
        // The start page asks for today's tasks next; without this scan np would not know the file exists yet.
        let _ = self.pool.scan(&self.vault).await;
        Ok(TodayOutcome {
            rel,
            created: true,
            carried_from,
            carried: carried.len() as u64,
            tagged,
            untagged,
        })
    }

    /// A further note for `today`: `daily/<today>-<title or n>.md`, with the date and heading already in it.
    pub fn new_day_note(&self, today: &str, title: Option<&str>) -> Result<String, IpcError> {
        let text = crate::daily::render_day_note(today, title)
            .ok_or_else(|| IpcError::io(today, "not a calendar day; Jott names daily notes YYYY-MM-DD"))?;
        let rel = crate::daily::day_note_rel(today, title, |rel| self.vault.join(rel).exists());
        files::create_note(&self.vault, &rel).map_err(IpcError::from)?;
        files::write_note(&self.vault, &rel, text.as_bytes()).map_err(IpcError::from)?;
        self.local(LocalRecord::new("created").with_rel(&rel).with_bytes(text.len() as u64));
        self.queue.note_saved(&rel);
        self.history.touch();
        Ok(rel)
    }

    /// Tick or untick one task's box, in the note it is written in.
    ///
    /// `text` is what np reported for that line; a line that no longer holds it is refused as `changedOnDisk` rather
    /// than ticked, because the box on it may belong to a different task now. An unchanged box writes nothing.
    pub fn set_task_done(&self, rel: &str, line: u64, text: &str, done: bool) -> Result<WriteResult, IpcError> {
        let bytes = files::read_note(&self.vault, rel).map_err(IpcError::from)?;
        match crate::daily::tick(&bytes, line, text, done) {
            Err(crate::daily::TickRefusal::Moved) => Err(IpcError {
                kind: ErrorKind::ChangedOnDisk,
                message: format!(
                    "line {line} of {rel} no longer says \"{text}\" — the note changed since it was indexed, so Jott \
                     left it alone. Open the note to tick it there."
                ),
            }),
            Ok(None) => self.write_result(rel),
            Ok(Some(next)) => {
                if let Err(e) = files::write_note(&self.vault, rel, &next) {
                    self.local(LocalRecord::new("write-failed").with_rel(rel).with_detail(e.to_string()));
                    return Err(e.into());
                }
                self.local(LocalRecord::new("save").with_rel(rel).with_bytes(next.len() as u64));
                self.queue.note_saved(rel);
                self.history.touch();
                self.write_result(rel)
            }
        }
    }
}

/// Versions and sync (design: `docs/superpowers/specs/2026-11-23-git-versions-and-sync-design.md`). Every git call
/// runs on a blocking thread: a push waiting on a login prompt must not hold up the window.
impl VaultSession {
    /// How often the timer asks whether a version is owed. The quiet period itself is the person's setting.
    const HISTORY_TICK: Duration = Duration::from_secs(5);
    /// Closing waits this long for a last version (and a sync, when chosen) — within the same quit budget as the
    /// queue's drain. A push that takes longer carries on in git's own process after Jott has gone.
    const HISTORY_CLOSE_CAP: Duration = Duration::from_secs(4);

    pub fn history(&self) -> &Arc<History> {
        &self.history
    }

    /// The timer that makes versions once the vault has been quiet, and the sync on open when somebody chose it.
    /// Holds the session weakly, so a session nobody holds is not kept alive by its own timer.
    fn start_history(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let handle = tokio::spawn(async move {
            if let Some(session) = weak.upgrade() {
                let settings = session.history.settings();
                if settings.enabled && settings.sync_on_open_close {
                    session.sync_in_background().await;
                }
            }
            loop {
                tokio::time::sleep(Self::HISTORY_TICK).await;
                let Some(session) = weak.upgrade() else { break };
                if session.stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                if session.history.due() {
                    session.version_in_background().await;
                }
            }
        });
        *guarded(&self.history_task) = Some(handle);
    }

    async fn on_history<T: Send + 'static>(
        &self,
        work: impl FnOnce(&History) -> T + Send + 'static,
    ) -> Result<T, IpcError> {
        let history = self.history.clone();
        tokio::task::spawn_blocking(move || work(&history))
            .await
            .map_err(|e| IpcError { kind: ErrorKind::History, message: format!("the versions task stopped: {e}") })
    }

    async fn version_in_background(&self) {
        let Ok(result) = self.on_history(|h| h.version_now(None)).await else { return };
        self.record_version(&result);
    }

    async fn sync_in_background(&self) {
        let Ok(result) = self.on_history(|h| h.has_remote().then(|| h.sync())).await else { return };
        if let Some(result) = result {
            self.record_sync(&result);
        }
    }

    /// One journal line per version: how many paths, never which words.
    fn record_version(&self, result: &Result<jott_history::CommitOutcome, HistoryFault>) {
        match result {
            Ok(outcome) if outcome.version.is_some() => {
                self.local(LocalRecord::new("version").with_detail(format!("{} paths", outcome.paths.len())));
            }
            Ok(_) => {}
            Err(fault) => self.local(LocalRecord::new("version-failed").with_detail(fault.to_string())),
        }
    }

    fn record_sync(&self, result: &Result<jott_history::SyncOutcome, HistoryFault>) {
        use jott_history::SyncOutcome;
        match result {
            Ok(outcome) => {
                let detail = match outcome {
                    SyncOutcome::UpToDate => "up to date".to_string(),
                    SyncOutcome::Pushed { commits } => format!("pushed {commits}"),
                    SyncOutcome::Pulled { commits, paths } => format!("pulled {commits}, {} paths", paths.len()),
                    SyncOutcome::Merged { pulled, pushed, paths, kept_both } => format!(
                        "pulled {pulled}, pushed {pushed}, {} paths, {} kept both",
                        paths.len(),
                        kept_both.len()
                    ),
                };
                self.local(LocalRecord::new("sync").with_detail(detail));
                // Notes changed on disk: the watcher reports them to the window, and np is told to look again.
                if matches!(outcome, SyncOutcome::Pulled { .. } | SyncOutcome::Merged { .. }) {
                    self.queue.paths_changed();
                }
            }
            Err(fault) => self.local(LocalRecord::new("sync-failed").with_detail(fault.to_string())),
        }
    }

    async fn close_history(&self) {
        let settings = self.history.settings();
        if !settings.enabled {
            return;
        }
        let history = self.history.clone();
        let sync = settings.sync_on_open_close;
        let work = tokio::task::spawn_blocking(move || {
            let version = history.version_now(None);
            let synced = (sync && history.has_remote()).then(|| history.sync());
            (version, synced)
        });
        if let Ok(Ok((version, synced))) = tokio::time::timeout(Self::HISTORY_CLOSE_CAP, work).await {
            self.record_version(&version);
            if let Some(synced) = synced {
                self.record_sync(&synced);
            }
        }
    }

    pub async fn history_status(&self) -> Result<HistoryStatus, IpcError> {
        self.on_history(|h| h.status()).await
    }

    /// Look for git again — the "Check again" button, after somebody installed it.
    pub async fn history_check_git(&self) -> Result<HistoryStatus, IpcError> {
        self.on_history(|h| {
            h.check_git();
            h.status()
        })
        .await
    }

    /// Use the git at `path`, or search again when `None`.
    pub async fn history_set_git_path(&self, path: Option<String>) -> Result<HistoryStatus, IpcError> {
        self.on_history(move |h| h.set_git_path(path.as_deref()).map(|()| h.status()))
            .await?
            .map_err(|e| IpcError::io("git.json", e))
    }

    pub async fn history_enable(&self) -> Result<HistoryStatus, IpcError> {
        let (result, status) = self.on_history(|h| (h.enable(), h.status())).await?;
        let first = result?;
        self.local(LocalRecord::new("history-on").with_detail(match status.layout {
            Some(jott_history::Layout::AppData) => "repository in app data",
            _ => "repository in the folder",
        }));
        if let Some(outcome) = first {
            self.record_version(&Ok(outcome));
        }
        Ok(status)
    }

    pub async fn history_disable(&self) -> Result<HistoryStatus, IpcError> {
        let status = self.on_history(|h| {
            h.disable();
            h.status()
        })
        .await?;
        self.local(LocalRecord::new("history-off"));
        Ok(status)
    }

    pub async fn history_set_identity(&self, name: String, email: String) -> Result<HistoryStatus, IpcError> {
        let (result, status) = self.on_history(move |h| (h.set_identity(&name, &email), h.status())).await?;
        self.record_version(&result);
        result?;
        Ok(status)
    }

    pub async fn history_set_options(&self, quiet_secs: u64, sync_on_open_close: bool) -> Result<HistoryStatus, IpcError> {
        self.on_history(move |h| {
            h.set_options(quiet_secs, sync_on_open_close);
            h.status()
        })
        .await
    }

    /// "Save a version now". A failure lands in the status's `problem`, where the panel already shows it.
    pub async fn history_version_now(&self) -> Result<HistoryStatus, IpcError> {
        let (result, status) = self.on_history(|h| (h.version_now(None), h.status())).await?;
        self.record_version(&result);
        Ok(status)
    }

    /// The versions of one note, newest first, across renames.
    pub async fn history_versions(&self, rel: String) -> Result<Vec<jott_history::Version>, IpcError> {
        files::PathGuard::new(&self.vault).resolve(&rel).map_err(IpcError::from)?;
        Ok(self.on_history(move |h| h.versions(&rel)).await??)
    }

    /// A version's text, for the preview. `rel` is the note's path in that version.
    pub async fn history_version_text(&self, id: String, rel: String) -> Result<String, IpcError> {
        files::PathGuard::new(&self.vault).resolve(&rel).map_err(IpcError::from)?;
        let shown = rel.clone();
        let bytes = self.on_history(move |h| h.bytes_at(&id, &rel)).await??;
        String::from_utf8(bytes)
            .map_err(|_| IpcError { kind: ErrorKind::NotUtf8, message: format!("that version of {shown} is not text Jott can show") })
    }

    /// Put an old version back as a new one. What is on disk now is saved as a version first, so the restore itself
    /// can be undone; then the old bytes go through `save_note` — the same atomic write as typing.
    pub async fn history_restore(&self, rel: String, id: String, version_rel: String) -> Result<WriteResult, IpcError> {
        let guard = files::PathGuard::new(&self.vault);
        guard.resolve(&rel).map_err(IpcError::from)?;
        guard.resolve(&version_rel).map_err(IpcError::from)?;
        let short: String = id.chars().take(7).collect();
        let (before, bytes) = self
            .on_history(move |h| {
                let before = h.version_now(None);
                let bytes = before.as_ref().ok().map(|_| h.bytes_at(&id, &version_rel));
                (before, bytes)
            })
            .await?;
        self.record_version(&before);
        before?;
        let bytes = bytes.expect("read when the version before succeeded")?;
        let text = String::from_utf8(bytes)
            .map_err(|_| IpcError { kind: ErrorKind::NotUtf8, message: format!("that version of {rel} is not text Jott can edit") })?;
        let written = self.save_note(&rel, &text)?;
        let message = format!("Jott: restored {rel} to version {short}");
        let after = self.on_history(move |h| h.version_now(Some(&message))).await?;
        self.record_version(&after);
        self.local(LocalRecord::new("restored").with_rel(&rel).with_detail(format!("version {short}")));
        Ok(written)
    }

    pub async fn history_connect(&self, url: String) -> Result<HistoryStatus, IpcError> {
        let (result, status) = self.on_history(move |h| (h.connect(&url), h.status())).await?;
        result?;
        // The host only: an address can carry a path somebody considers private, and the log is sent to others.
        let host = status.remote.as_deref().map(remote_host).unwrap_or_default();
        self.local(LocalRecord::new("remote-connected").with_detail(host));
        Ok(status)
    }

    pub async fn history_disconnect(&self) -> Result<HistoryStatus, IpcError> {
        let (result, status) = self.on_history(|h| (h.disconnect(), h.status())).await?;
        result?;
        self.local(LocalRecord::new("remote-disconnected"));
        Ok(status)
    }

    /// "Sync now". The outcome — or git's sentence — is the status's `lastSync`.
    pub async fn history_sync(&self) -> Result<HistoryStatus, IpcError> {
        let (result, status) = self.on_history(|h| (h.sync(), h.status())).await?;
        self.record_sync(&result);
        Ok(status)
    }

    /// Incoming backlinks, outgoing links, and vault-wide unresolved links. Asks `np`'s `links.list` on the reader
    /// connection when available, falling back to a live local walk when `np` has not scanned yet or is absent.
    pub async fn list_links(&self, rel: Option<&str>) -> Result<NoteLinksViewDto, IpcError> {
        if let Some(r) = rel {
            files::PathGuard::new(&self.vault).resolve(r).map_err(IpcError::from)?;
        }
        let supports_links = self.pool.info().methods.iter().any(|m| m == "links.list");
        let (np_scoped, np_all) = if supports_links {
            let started = std::time::Instant::now();
            let scoped = match self.pool.links_list(&self.vault, rel).await {
                Ok(ans) => {
                    self.record("links.list", started.elapsed(), "applied");
                    Some(ans)
                }
                Err(fault) => {
                    self.record_fault("links.list", started.elapsed(), fault.code, &fault.message);
                    None
                }
            };
            let all = if rel.is_some() && scoped.as_ref().is_some_and(|a| a.indexed) {
                self.pool.links_list(&self.vault, None).await.ok()
            } else {
                None
            };
            (scoped, all)
        } else {
            (None, None)
        };
        let vault = self.vault.clone();
        let rel_owned = rel.map(str::to_string);
        tokio::task::spawn_blocking(move || {
            crate::vault::links::build_links_view(&vault, rel_owned.as_deref(), np_scoped, np_all)
        })
        .await
        .map_err(|e| IpcError::io(rel.unwrap_or(""), e))
    }

    /// Preview every incoming and outgoing link rewrite needed if `from` is renamed or moved to `to`.
    pub fn preview_relink(&self, from: &str, to: &str) -> Result<RelinkPlanDto, IpcError> {
        let guard = files::PathGuard::new(&self.vault);
        guard.resolve(from).map_err(IpcError::from)?;
        guard.resolve(to).map_err(IpcError::from)?;
        Ok(crate::vault::links::plan_relink(&self.vault, from, to))
    }

    /// Apply approved link rewrites, notify the ingest queue and git history for every modified note.
    pub fn apply_relink(&self, edits: &[LinkRewriteDto]) -> Result<Vec<String>, IpcError> {
        let touched = crate::vault::links::apply_relink(&self.vault, edits).map_err(IpcError::from)?;
        for rel in &touched {
            let _ = buffers::clear_mirror_in(&self.data, &self.vault, rel);
            self.local(LocalRecord::new("relinked").with_rel(rel));
            self.queue.note_saved(rel);
        }
        if !touched.is_empty() {
            self.history.touch();
        }
        Ok(touched)
    }

    /// File one converted OKF concept into a bundle, optionally archiving its raw original under
    /// `<bundle>/references/originals/` and rewriting unambiguous incoming links across the vault.
    pub fn okf_file_into_bundle(
        &self,
        req: &crate::okf::cluster::FileIntoBundleRequest,
        today: &str,
        now_ms: i64,
    ) -> Result<crate::okf::cluster::FiledOutcome, String> {
        let outcome = crate::okf::cluster::file_into_bundle(&self.vault, req, today, now_ms)?;
        let _ = buffers::clear_mirror_in(&self.data, &self.vault, &req.source_rel);
        let _ = buffers::clear_mirror_in(&self.data, &self.vault, &outcome.concept_rel);
        self.local(
            LocalRecord::new("okf-filed")
                .with_rel(&outcome.concept_rel)
                .with_detail(format!("from {}", req.source_rel)),
        );
        self.queue.note_saved(&outcome.concept_rel);
        for idx in &outcome.indexes {
            self.queue.note_saved(idx);
        }
        for relinked in &outcome.relinked {
            let _ = buffers::clear_mirror_in(&self.data, &self.vault, relinked);
            self.queue.note_saved(relinked);
        }
        self.queue.paths_changed();
        self.history.touch();
        Ok(outcome)
    }

    /// Write batch-clustered OKF concepts into a bundle, archive cited loose notes, and rewrite incoming links.
    pub fn okf_write_cluster(
        &self,
        accepted: &crate::okf::cluster::AcceptedCluster,
        today: &str,
        now_ms: i64,
    ) -> Result<crate::okf::cluster::ClusterWritten, String> {
        let written = crate::okf::cluster::write_cluster(&self.vault, accepted, today, now_ms)?;
        for c in &written.concepts {
            let _ = buffers::clear_mirror_in(&self.data, &self.vault, c);
            self.local(LocalRecord::new("okf-clustered").with_rel(c));
            self.queue.note_saved(c);
        }
        for idx in &written.indexes {
            self.queue.note_saved(idx);
        }
        for relinked in &written.relinked {
            let _ = buffers::clear_mirror_in(&self.data, &self.vault, relinked);
            self.queue.note_saved(relinked);
        }
        for c in &accepted.concepts {
            for src in &c.source_rels {
                let _ = buffers::clear_mirror_in(&self.data, &self.vault, src);
            }
        }
        self.queue.paths_changed();
        self.history.touch();
        Ok(written)
    }

    /// Save a dropped or pasted raster image (`base64`) into `assets/` at the vault root.
    pub fn save_image_asset(&self, name: &str, base64: &str) -> Result<SavedImageDto, IpcError> {
        let bytes = crate::vault::images::decode_base64(base64)
            .map_err(|why| IpcError::io(name, why))?;
        let saved = crate::vault::images::save_image_asset(&self.vault, name, &bytes).map_err(IpcError::from)?;
        if !saved.deduplicated {
            self.local(LocalRecord::new("image-added").with_rel(&saved.rel).with_bytes(bytes.len() as u64));
            self.queue.paths_changed();
            self.history.touch();
        }
        Ok(saved)
    }

    /// Read a raster image inside the vault behind `PathGuard` for inline preview rendering.
    pub fn read_vault_image(&self, rel: &str) -> Result<VaultImageDto, IpcError> {
        crate::vault::images::read_vault_image(&self.vault, rel).map_err(IpcError::from)
    }

    /// Local catalog of vault images (with `![alt]` captions and linking notes) and `#tags`.
    pub fn vault_index_extras(&self) -> Result<VaultIndexExtrasDto, IpcError> {
        Ok(crate::vault::images::collect_vault_extras(&self.vault))
    }

    /// Resolve a vault-relative path (`rel`, or empty for the vault root) to its safe OS path for "Reveal in folder".
    pub fn resolve_entry_path(&self, rel: Option<&str>) -> Result<String, IpcError> {
        match rel.filter(|r| !r.trim().is_empty()) {
            Some(r) => {
                let resolved = files::PathGuard::new(&self.vault).resolve(r).map_err(IpcError::from)?;
                if std::fs::symlink_metadata(&resolved).is_err() {
                    return Err(FileError::NotFound { rel: r.to_string() }.into());
                }
                Ok(resolved.display().to_string())
            }
            None => Ok(self.vault.display().to_string()),
        }
    }
}

/// `https://github.com/ana/notes.git` → `github.com`; `git@gitlab.com:ana/notes.git` → `gitlab.com`.
fn remote_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', ':']).next().unwrap_or_default();
    authority.rsplit_once('@').map_or(authority, |(_, host)| host).to_string()
}

impl Drop for VaultSession {
    fn drop(&mut self) {
        // The last handle went, so the vault is closed whether or not `close` was called. A dropped
        // session that kept a thread alive would make every test — and every quit — hang in exactly the
        // way this one did the first time.
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.stop_reranker_job();
        self.stop_embedding_job();
        if let Some(task) = guarded(&self.watch_task).take() {
            task.abort();
        }
        if let Some(task) = guarded(&self.history_task).take() {
            task.abort();
        }
    }
}

impl From<TreeEntry> for NodeEntry {
    fn from(entry: TreeEntry) -> NodeEntry {
        NodeEntry {
            rel: entry.rel,
            kind: entry.kind,
            size: entry.size,
            mtime_ms: (entry.mtime != SystemTime::UNIX_EPOCH).then(|| to_millis(&entry.mtime)),
            state: entry.state,
        }
    }
}

impl From<crate::vault::files::LinkRef> for LinkRefDto {
    fn from(link: crate::vault::files::LinkRef) -> LinkRefDto {
        LinkRefDto { src: link.src, line: link.line, target: link.target }
    }
}

impl From<crate::np::outcomes::Hit> for HitDto {
    fn from(hit: crate::np::outcomes::Hit) -> HitDto {
        HitDto {
            path: hit.path,
            snippet: hit.snippet,
            kind: hit.kind,
            score: hit.score,
            bm25: hit.bm25,
            cosine: hit.cosine,
            matched_exactly: hit.matched_exactly,
            rerank_score: hit.rerank_score,
            rerank_rank_before: hit.rerank_rank_before,
            rerank_rank_after: hit.rerank_rank_after,
            source_note: hit.source_note,
            linked_notes: hit.linked_notes,
            linked_from: hit.linked_from,
        }
    }
}

impl From<MirroredBuffer> for MirroredText {
    fn from(mirror: MirroredBuffer) -> MirroredText {
        MirroredText {
            text: String::from_utf8_lossy(&mirror.text).into_owned(),
            mtime_ms: mirror.mtime_ms(),
            hash: mirror.hash,
        }
    }
}

/// §11's close-out, in the one shape every door can call it: the `flush_on_close` command, and the shell's event
/// loop being told to quit (`RunEvent::ExitRequested`).
///
/// Both halves take by value because both doors mean *leaving*: the session is closed for good, and whoever held
/// the warm child has handed it back. Nothing here waits on a model — `VaultSession::close` bounds the pass in
/// flight by the queue's own cap, and the unclaimed child gets 500 ms of goodbye before it is dropped. The whole
/// body lives in the core so that a headless suite can prove it happens (`tests/ipc_surface.rs`, `quitting_*`);
/// what lives in the shell is only the asking (`tests/shell_quit.rs`).
pub async fn flush_on_quit(session: Option<Arc<VaultSession>>, warm: Option<Arc<crate::np::client::NpClient>>) {
    if let Some(session) = session {
        // Drain what is owed, save the stamps, stop watching, and ask this vault's np children politely.
        session.close().await;
    }
    // A warm child nobody claimed — Jott started np for the handshake and never opened a folder. An np left
    // running after Jott exits holds its index open on Windows, which is §3's lock friction.
    if let Some(client) = warm {
        let _ = client.shutdown_within(Duration::from_millis(500)).await;
    }
}

/// What the shell asks once at startup: is np there, and what does it say it can do.
///
/// The answer is a value, not a panic or a fatal error. A machine without np gets the same window —
/// tree, editor, save, everything except search and embedding (§1) — with one line saying what is
/// missing and how to install it (§2).
pub async fn read_np_info(source: &NpSource) -> Result<NpInfo, NpGone> {
    let (client, info) = read_np_info_warm(source).await?;
    // This child was only ever a telephone; nothing is waiting for it to stay.
    let _ = client.shutdown_within(Duration::from_secs(5)).await;
    Ok(info)
}

/// The same question, keeping the child: the startup handshake and the first session's writer are the same
/// conversation, and Jott used to have it twice — start np, ask `initialize`, kill it, then start it again when
/// a vault opened. Measured against the real binary, a spawn and handshake is ~2 ms and an idle child is ~8 MB,
/// so this is not a speed-up; it is one less process that exists for no reason, and — since Windows scans each
/// new executable on first run — one less thing for antivirus to notice.
///
/// Whoever takes the client owns shutting it down. An np left running at quit holds its index open on Windows,
/// which is precisely the lock friction §3 is about.
pub async fn read_np_info_warm(source: &NpSource) -> Result<(Arc<crate::np::client::NpClient>, NpInfo), NpGone> {
    let client = crate::np::client::NpClient::spawn(source.path())
        .await
        .map_err(|e| NpGone::Fault(format!("could not start {}: {e}", source.path().display())))?;
    // No workspace is named: the version floor is a property of the binary, and every method that works
    // names its own vault (§18.6). Asking here with one would make the startup check depend on which
    // folder was open last time.
    //
    // Progress is asked for because this child does not go away: it becomes the pool's writer, and np 0.4.0 only
    // streams `np/progress` to a connection whose `initialize` sent the flag. Asking with `false` here would leave
    // the one connection that indexes everything silent for the whole run.
    let answer = client
        .request("initialize", serde_json::json!({ "notifications": true }))
        .await
        .map_err(|fault| NpGone::Fault(fault.message))?;
    let info = crate::np::handshake::parse_initialize(&answer).map_err(NpGone::Missing)?;
    Ok((Arc::new(client), info))
}

/// Why the startup handshake failed, in a form the window can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NpGone {
    /// np was not found, is not executable, or is too old — Task 2's own verdict.
    Missing(NpMissing),
    /// np started and answered with something unusable, or the pipe broke. Its sentence, kept.
    Fault(String),
}

impl NpGone {
    pub fn payload(&self, os: Os) -> NpMissingPayload {
        match self {
            NpGone::Missing(missing) => np_missing_payload(missing, os),
            // A fault from the handshake is not a version problem, and saying so cost a colleague an
            // afternoon: every failure to reach np used to end in "np is too old … replace np.exe", including
            // this one, which was Jott starting np without telling it to serve. So the hint says where to look
            // (the About panel names the exact file) and where to report it, and accuses nobody.
            NpGone::Fault(message) => NpMissingPayload {
                message: message.clone(),
                install_hint: format!(
                    "Jott could not get an answer from the np it runs; Jott needs np {} or newer. \
                     About (in the sidebar) names that file — if it is not the copy inside the installer, \
                     unset NP_PATH and restart Jott. If it is, please report it at {}/issues with a line \
                     from the log.",
                    version_text(),
                    crate::about::REPO_URL
                ),
            },
        }
    }
}

// (The `Path` variant is the honest one: this says "try to run `np`", and it will fail if there is none.)
/// The inputs for a session on a machine where np could not be asked anything.
///
/// A vault still opens: the tree, the editor, saves, renames and trash are all local work (§1). What this
/// stands for is "no usable np" — every method on the resulting pool answers *could not talk to np*, which
/// is the truth rather than a guess. The empty `methods` list and `progress: false` claim nothing about
/// any real build, and no consent prompt appears because asking np about models fails first.
pub fn np_absent() -> (NpSource, NpInfo) {
    let info = NpInfo {
        version: "0.0.0".into(),
        protocol: 1,
        methods: Vec::new(),
        features: crate::np::NpFeatures { local_model: false, fetch: false, vision: false },
        data_dir: String::new(),
        progress: false,
    };
    (NpSource::Env(std::ffi::OsString::from("np").into()), info)
}

/// Whether np's config names an embedding server as its provider.
fn server_named(np_config: Option<&std::path::Path>) -> bool {
    np_config
        .and_then(crate::ingest::consent::embedding_provider_named)
        .is_some_and(|p| p.eq_ignore_ascii_case("openai-compatible"))
}

/// Settings → Models' embedding server row: the settings, plus what they mean for the open folder.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EmbedServerView {
    #[serde(flatten)]
    pub status: crate::embed_server::EmbedServerStatus,
    /// np's config names the server as its provider.
    pub in_use: bool,
    /// The open folder may send note text to the server's host.
    pub allowed_here: bool,
    /// This np can take vectors from a server (0.10.0 or newer).
    pub np_supports: bool,
}

impl EmbedServerView {
    /// The row with no folder open: nothing is in use or allowed that Jott could know about.
    pub fn without_folder(status: crate::embed_server::EmbedServerStatus) -> Self {
        Self { status, in_use: false, allowed_here: false, np_supports: false }
    }
}

/// What the registry remembers, beside the tree: the recents menu and the consent decision (§12).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistryInfo {
    pub recent: Vec<String>,
    pub consent: Consent,
}


/// What the consent card shows when an answer is on record and vectors still do not exist.
///
/// Everything here is np's own state read back: which setting is short, the lines that would close it, what
/// `auto_fetch` says today, and which file all of that lives in. Deliberately absent: a claim that *Jott* wrote
/// `auto_fetch`. Presence in someone's config proves only presence, and §4 is about the difference.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConsentHelp {
    /// `"providerMissing" | "modelMissing" | "providerOther" | "configUnreadable" | "ready"` — `SettingsGap`
    /// spelled for the wire, and pinned word for word against the TypeScript union by `src/lib/ipc.test.ts`.
    pub gap: String,
    /// The provider np's config names today, quoted as written. A setting name, never note content.
    pub provider: Option<String>,
    /// The model Jott would name in the lines below: np's configured one, or this build's built-in default.
    pub model_id: Option<String>,
    /// TOML that would close the gap. Empty when it is not Jott's place to say (`providerOther`, `ready`).
    pub lines_to_add: Vec<String>,
    /// The np config file those lines belong in.
    pub config_path: Option<PathBuf>,
    /// What np's file says about `[models] auto_fetch` right now — the key Jott writes when it records an answer.
    /// `None` means the file is unreadable or absent, which the card words as "np's default", not as "no".
    pub auto_fetch: Option<bool>,
}

/// What the status line's model dot is drawn from: whether embeddings are configured at all, which model that means,
/// and whether note-processor reports its bytes as present on this disk.
///
/// Every field is np's answer, and every `None` means nobody said — not "no". A folder whose np did not answer gets a
/// dot that says "unknown", never a grey one that reads as "off": those are two different instructions to a person, and
/// v0.0.17 already learned what it costs when the window flattens them (`ErrorKind::NpGone` vs `NpRefused`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingsStatus {
    /// A download np says is running for this folder: which model, how far, and the size when np announced one.
    /// `None` means np's marker list was empty — nobody is fetching, or nobody answered.
    pub downloading: Option<Downloading>,
    /// np's `embeddings.provider`, quoted as written — including `"none"`, which is an answer and not an absence.
    pub provider: Option<String>,
    /// The model this folder would embed with: np's configured one, else the single entry its `pinned` table names.
    pub model_id: Option<String>,
    /// Are the model's bytes here? `None` means np was unreachable, or its models directory would not list — an
    /// unreadable directory is nobody's verdict about a download (`artifact_present` answers "no" for a gate that must
    /// fail closed; a dot has no such reason to guess).
    pub present: Option<bool>,
    /// What the download costs, **for `modelId`** — from np's pinned table, and never "the table's one entry" once a
    /// different model was named. A price attached to the wrong model is Jott's arithmetic wearing np's authority.
    pub bytes_total: Option<u64>,
    /// np's settings file exists and will not parse. That is not "no provider", and it must not be drawn as
    /// embeddings-off: the same flattening the consent card refuses (`SettingsGap::ConfigUnreadable`) would have the dot
    /// telling somebody to switch embeddings on in a folder whose np cannot read its own config.
    pub config_unreadable: bool,
    /// np's own sentence for a models directory it could not list, when it sent one. A result rather than a fault — np
    /// is running and reporting that it cannot look — so the dot quotes it instead of saying "did not answer".
    pub models_dir_error: Option<String>,
}

/// The payload for `np://missing`: what is wrong, and how to fix it on this platform (§2).
/// The floor as a person reads it — the same function an install hint quotes, so a refusal and its fix cannot name
/// different versions.
fn version_text() -> String {
    crate::np::resolve::min_version_text()
}

pub fn np_missing_payload(missing: &NpMissing, os: Os) -> NpMissingPayload {
    NpMissingPayload { message: missing.to_string(), install_hint: install_hint(missing, os) }
}

fn to_millis(when: &SystemTime) -> u64 {
    when.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Until this vault has an answer, np gets no free hand: `[models] auto_fetch` defaults to yes and a plain
/// `search` will fetch its built-in model — measured here at 309,855,456 bytes, on the first query, with
/// nobody asked. §12's promise is that the person hears about the download *first*, so an undecided vault
/// writes "no" and the prompt that follows offers one click to reverse it. A recorded answer is left exactly
/// as it is: reopening a vault is not a new question, and undoing someone's "yes" on relaunch would be worse
/// than the hole being closed.
///
/// Best effort in both directions. A config that cannot be written stays np's own problem to report — it is
/// not a reason to fail opening a folder — and a config that cannot be parsed is left alone rather than
/// rewritten over, since Jott did not write it.
fn hold_np_fetching_until_asked(consent: Consent, np_config: Option<&std::path::Path>) {
    use crate::ingest::consent::{auto_fetch_allowed, consent_file_is_unreadable, set_auto_fetch};

    if consent != Consent::Undecided {
        return;
    }
    let Some(path) = np_config else { return };
    if consent_file_is_unreadable(path) || !auto_fetch_allowed(path) {
        // Already "no", or a file whose meaning nobody can read: in neither case does Jott have a change to
        // make that is worth touching someone's configuration for.
        return;
    }
    let _ = set_auto_fetch(path, false);
}

/// A window's event stream reported an error. Is the stream worth keeping?
///
/// `Lagged` means the webview was not reading fast enough and some rows were dropped — about one slow paint, not
/// about a closed session. The bridge used to treat every error as the end, so a burst of events left a window
/// that could never show progress again: when a runaway rescan emitted 6,885 rows in 142 seconds the stream died,
/// and a 295 MB model download ran with nothing on screen to say so. The row nobody read is gone either way; the
/// next one is worth delivering. `Closed` — the session dropped — is the only real end.
pub fn bridge_stays(error: &tokio::sync::broadcast::error::RecvError) -> bool {
    matches!(error, tokio::sync::broadcast::error::RecvError::Lagged(_))
}

/// Settings → Models' embedding row.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingModelStatus {
    pub model_id: String,
    /// The bytes are on disk. `None`: np was not asked or did not answer.
    pub present: Option<bool>,
    /// The download's size as np prices it, else this build's pin.
    pub bytes_total: Option<u64>,
    /// np's fetch marker for this model, when one exists.
    pub downloading: Option<Downloading>,
    /// `fetching` while the download Jott started runs.
    pub busy: Option<String>,
    /// The last download that failed, in np's words.
    pub error: Option<String>,
    /// Embeddings are switched on for this folder.
    pub enabled: bool,
    /// np embeds through a server rather than a local model, so there is nothing to download.
    pub external: bool,
}

/// One download in flight, as np's fetch marker described it. Bytes only — no speed, no finish time: an estimate
/// of either would be Jott's arithmetic wearing np's authority, and a person watching a bar cares more about a
/// true number than a smooth one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Downloading {
    pub model_id: String,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
}

/// np's own default for `[search] rerank_top_n`, which applies while the config file does not name one.
pub const RERANK_TOP_N_DEFAULT: i64 = 5;

/// The ranking model's standing, for the settings panel (np 0.7.0, F51). Every `None` is "nobody said".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RerankerStatus {
    /// This np has the rerank stage and the runtime to run it (0.7.0+, built with `local_model`).
    pub supported: bool,
    pub np_version: String,
    pub model_id: String,
    /// The bytes are on disk at the size the pin expects. `None`: np was not asked, or did not answer.
    pub present: Option<bool>,
    /// np's own words for the file (`absent`, `present, size matches the pin`, …).
    pub state: Option<String>,
    /// np's fetch marker for the reranker, when one exists.
    pub downloading: Option<Downloading>,
    /// `fetching` or `installing` while a child Jott started is running.
    pub busy: Option<String>,
    /// The last fetch or install that failed, in np's words.
    pub error: Option<String>,
    pub manual: ManualDownloadDto,
    /// `[search] rerank_top_n` as np's config states it; `None` means np's default applies.
    pub top_n: Option<i64>,
    pub top_n_default: i64,
    /// The np config file that setting lives in — named so a person can find it.
    pub config_path: Option<PathBuf>,
}

/// Where to download the ranking model by hand, and what np will check it against.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManualDownloadDto {
    pub url: String,
    pub file_name: String,
    pub sha256: String,
    pub bytes: u64,
}

impl ManualDownloadDto {
    pub fn pinned() -> ManualDownloadDto {
        let pin = &crate::np::rerank::MANUAL_DOWNLOAD;
        ManualDownloadDto {
            url: pin.url.to_string(),
            file_name: pin.file_name.to_string(),
            sha256: pin.sha256.to_string(),
            bytes: pin.bytes,
        }
    }
}

