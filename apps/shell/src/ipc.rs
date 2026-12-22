//! The Tauri layer: every command here is a name the webview calls and one call into `jott-core::ipc`.
//!
//! There is deliberately no logic in this file. The whole surface — what an escaping path does, what a save
//! answers with, which connection a search goes to — is decided in the core, where it is tested on any
//! machine (`crates/jott-core/tests/ipc_surface.rs`). This crate needs webkit2gtk or WebView2 to build at
//! all, so the most useful thing it can be is thin: what is untested here is argument passing and event
//! emission, nothing else.

use jott_core::about::AboutInfo;
use jott_core::chat::{ChatFailure, ChatService, ChatSettingsDto, ChatStatus, OkfDraft, TurnDto};
use jott_core::embed_server::{EmbedServer, EmbedServerSettings};
use jott_core::llm::{Slot, SystemSecrets, Tokens, TokensStatus};
use jott_core::app_paths::app_data_dir;
use jott_core::sync::guarded;
use jott_core::diagnostics::{Journal, LocalRecord, RunRecord};
use jott_core::history::HistoryStatus;
use jott_core::ingest::consent::np_config_path;
use jott_core::ingest::queue::ConsentOffer;
use jott_core::ipc::{
    self, ConsentAnswerDto, ConsentHelp, Diagnostics, EmbedServerView, EmbeddingModelStatus, EmbeddingsStatus, IpcError,
    NpMissingPayload,
    RerankerStatus,
    ItemsDto, ItemsQuery, NoteContent, RegistryInfo, RenameOutcome, SearchResults, TodayOutcome, VaultListing,
    VaultSession, WriteResult,
};
use jott_core::np::client::NpClient;
use jott_core::np::resolve::{current_os, resolve_np, NpSource};
use jott_core::np::NpInfo;
use jott_core::vault::store::{to_abs, Consent, RegisterWarning, VaultStore};
use jott_history::Version;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::broadcast::error::RecvError;

pub struct App {
    /// The registry: recents and the consent decision, in the app data dir (§12).
    store: VaultStore,
    /// Where per-vault state lives, handed to every session so nothing reads the environment later.
    data: PathBuf,
    /// np, once it has answered the handshake. `None` means nobody has asked yet or nobody could reach it.
    np: Mutex<Option<(NpSource, NpInfo)>>,
    /// Why np could not be reached, kept for the window to ask about (`np_status`) as well as be told
    /// (`np://missing`). An event emitted before the webview has listeners is a message into an empty room.
    problem: Mutex<Option<NpMissingPayload>>,
    session: Mutex<Option<Arc<VaultSession>>>,
    /// `<app_data>/logs/jott.jsonl` — the file §19's hand-off asks for. One per run, shared by every vault
    /// opened in it, because "what happened this afternoon" is the question it answers.
    journal: Arc<Journal>,
    /// True when `data` is a temp folder because the real app data dir was unwritable. The run line says so, and
    /// every session opened from here inherits it — unsaved drafts land wherever Jott could write, and someone
    /// reading the log tomorrow should be able to tell that folder from the one they chose.
    state_fallback: bool,
    /// The folder holding the np we ship inside the installer (`$RESOURCES/np`). Empty when there is none —
    /// a source build without `scripts/fetch-np` — and resolution then falls through to PATH as it always did.
    np_bundle: PathBuf,
    /// The child the startup handshake started, kept for the first vault to use instead of being killed and
    /// started again. Taken when a session opens; shut down at quit if no vault ever claimed it, because an np
    /// left running after Jott exits keeps its index open on Windows.
    warm: Mutex<Option<Arc<NpClient>>>,
    /// The chat's settings, conversation and Stop. Its tokens live in the operating system's credential store.
    chat: Arc<ChatService>,
    /// Settings → Models' embedding server, attached to every session so each folder knows whether it may use it.
    embed_server: Arc<EmbedServer>,
    /// One token for every endpoint, or one each: every token above is read through this.
    tokens: Arc<Tokens>,
}

impl App {
    /// Open what the app knows about at startup. A registry that cannot be read is not a reason not to
    /// show a window — Task 6 quarantines the broken file and starts empty.
    pub fn startup(np_bundle: PathBuf) -> App {
        let (data, state_fallback) =
            app_data_dir().map(|data| (data, false)).unwrap_or_else(|_| (std::env::temp_dir().join("jott"), true));
        let store = VaultStore::new(data.clone());
        let journal = Arc::new(Journal::open(&data));
        let tokens = Arc::new(Tokens::open(&data, Arc::new(SystemSecrets)));
        let chat = Arc::new(ChatService::open(&data, tokens.clone()));
        let embed_server = Arc::new(EmbedServer::open(&data, tokens.clone()));
        App {
            chat,
            embed_server,
            tokens,
            store,
            data,
            np_bundle,
            journal,
            state_fallback,
            np: Mutex::new(None),
            problem: Mutex::new(None),
            session: Mutex::new(None),
            warm: Mutex::new(None),
        }
    }

    fn current(&self) -> Result<Arc<VaultSession>, IpcError> {
        guarded(&self.session).clone().ok_or_else(IpcError::no_vault)
    }

    /// Ask np once per run. A failure is remembered and turned into the fallback session's inputs, so the
    /// window keeps working on the parts of itself that do not need a model (§1).
    async fn np_pair(&self) -> (NpSource, NpInfo) {
        if let Some(pair) = guarded(&self.np).clone() {
            return pair;
        }
        let os = current_os();
        // The shipped copy first: `resolve_np` looks in this folder before it looks at PATH, so a Jott
        // install speaks to the np whose protocol pair it was built and tested against. `NP_PATH` still
        // outranks both — see §14 as amended.
        let lookup = if self.np_bundle.as_os_str().is_empty() { &self.data } else { &self.np_bundle };
        let outcome = match resolve_np(lookup) {
            // The handshake child is kept, not killed: the first vault opened uses it as its writer. An idle
            // np costs about 8 MB and a spawn-and-handshake is about 2 ms, so this is not a speed-up — it is
            // one process that stops existing purely to answer one question.
            Ok(source) => ipc::read_np_info_warm(&source)
                .await
                .map(|(client, info)| {
                    *guarded(&self.warm) = Some(client);
                    (source.clone(), info)
                })
                .map_err(|gone| gone.payload(os)),
            Err(missing) => Err(ipc::np_missing_payload(&missing, os)),
        };
        match outcome {
            Ok(pair) => {
                *guarded(&self.problem) = None;
                *guarded(&self.np) = Some(pair.clone());
                let (source, info) = &pair;
                let _ = self.journal.record_run(&RunRecord::new(
                    env!("CARGO_PKG_VERSION"),
                    Some(info.version.clone()),
                    Some(i64::from(info.protocol)),
                    Some(source.path()),
                    jott_core::about::source_label(source),
                    &self.data,
                    self.state_fallback,
                ));
                pair
            }
            Err(payload) => {
                *guarded(&self.problem) = Some(payload);
                // Written even when nothing answered: a log with no run line for this morning is read as "Jott
                // never ran", which sends someone checking the wrong machine.
                let _ = self.journal.record_run(&RunRecord::new(
                    env!("CARGO_PKG_VERSION"),
                    None,
                    None,
                    None,
                    "not found",
                    &self.data,
                    self.state_fallback,
                ));
                ipc::np_absent()
            }
        }
    }

    /// Register the folder, remember what was decided about embedding, and start its session. The previous
    /// vault's session is closed on a task of its own: it drains its ingest queue up to its cap (§11), and
    /// switching folders should not wait on that.
    async fn open(&self, handle: &AppHandle, path: &Path) -> Result<VaultListing, IpcError> {
        // Register first, always: it is what notices a folder sitting inside another np vault, and that
        // sentence belongs in the listing a re-pick returns as much as in the first one (§8.2).
        //
        // And refuse here, before anything is switched. This line used to end `.ok().flatten()`, which read
        // `NotADirectory` as "no warning" and replaced a working session with one aimed at a folder somebody had
        // already deleted — the window went on drawing the old rows while every command after it answered "is not a
        // folder I can open", until *Open…* picked a folder that exists (issue #2). A pick that cannot be honoured
        // now leaves the vault that was working exactly where it was, and answers with the registry's own sentence.
        let warning = self.store.register(path)?;
        let nested = match warning {
            Some(RegisterWarning::NestedVault { parent }) => Some(format!(
                "{} is inside another np vault ({}) — indexing here builds a second index",
                path.display(),
                parent.display()
            )),
            None => None,
        };

        // The same folder again (a picker re-picked, a recent clicked twice) is the same session: two
        // queues on one workspace would race over np's lock and both write the same stamp file, so this is
        // not a nicety. It does not re-detect np — the session speaks to the child it was opened with, and
        // installing np mid-session is what `np_problem` and a reopen are for.
        if let Some(current) = guarded(&self.session).clone() {
            if to_abs(current.vault()) == to_abs(path) {
                set_window_title(handle, path);
                return Ok(with_nested_warning(current.listing()?, nested));
            }
        }
        let consent = self.store.consent(path);
        let (source, info) = self.np_pair().await;
        // The handshake child, if nobody has used it yet. `None` by the second vault, which spawns its own.
        let warm = guarded(&self.warm).take();
        let session =
            VaultSession::open_in_with(source, info, warm, path, consent, np_config_path(), self.data.clone())
                .with_journal(self.journal.clone());
        session.attach_embed_server(self.embed_server.clone()).await;
        bridge(handle, &session);

        let previous = guarded(&self.session).replace(session.clone());
        if let Some(previous) = previous {
            tauri::async_runtime::spawn(async move { previous.close().await });
        }

        // §8.2: a vault inside a vault is legal, and worth one sentence about the second index it means.
        set_window_title(handle, path);
        Ok(with_nested_warning(session.listing()?, nested))
    }
}

/// One line per launch about the window itself, written the moment it appears.
///
/// Nobody who builds Jott can see it: this crate needs WebView2 or webkit even to compile, and no machine in our
/// loop runs one with a display attached. So when somebody reports "it opened white, then moved", the answer has to
/// come out of their log — what size the window came up at, where its top-left landed, and whether there was a saved
/// state file for this folder profile at all. Numbers and one word about a file; no paths, no note text.
///
/// "State file present" is not "the position was restored": the plugin restores only if the label is in that file
/// *and* the saved rectangle still intersects a monitor, so the sentence stops at what can be checked here.
pub fn note_window(handle: &AppHandle, window: &tauri::WebviewWindow) {
    let app = handle.state::<App>();
    // The plugin's own constant, not a string copied from its source: it honours `with_filename`, and a literal
    // here would quietly start reporting "no state file yet" about a file that exists under another name.
    let state_file = handle
        .path()
        .app_config_dir()
        .map(|dir| dir.join(tauri_plugin_window_state::DEFAULT_FILENAME).is_file())
        .unwrap_or(false);
    let saved = if state_file { "state file present" } else { "no state file yet" };
    let detail = match (window.inner_size(), window.outer_position()) {
        (Ok(size), Ok(pos)) => {
            format!("{}x{} with its top-left at +{}+{}; {saved}", size.width, size.height, pos.x, pos.y)
        }
        // Reachable on platforms whose getters refuse; on Windows tao does not return here — `outer_position`
        // panics on a failed `GetWindowRect` (tao-0.37.2 windows/window.rs:177-181). No story is attached to this
        // arm beyond "we could not read it": inventing "the window was mid-move" would be exactly the sort of
        // sentence this log exists to make unnecessary.
        _ => format!("geometry unreadable at show time; {saved}"),
    };
    let _ = app.journal.record_local(&LocalRecord::new("window").with_detail(detail));
}

/// The title says which folder is open.
///
/// A window titled "Jott" is fine until there are two of them, or until the same person works in `work-notes` and
/// `holiday-notes` on alternate days and types a paragraph into the wrong one. The folder name costs nothing and is
/// the only fact that tells those windows apart — in the taskbar too.
fn set_window_title(handle: &AppHandle, path: &Path) {
    use tauri::Manager;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.set_title(&format!("Jott — {name}"));
    }
}

/// One sentence, added once. The listing already carries whatever the walk itself had to complain about.
fn with_nested_warning(mut listing: VaultListing, nested: Option<String>) -> VaultListing {
    if let Some(sentence) = nested {
        if !listing.warnings.contains(&sentence) {
            listing.warnings.push(sentence);
        }
    }
    listing
}

/// Forward the two streams the window listens to. Each ends by itself when its session is dropped, because
/// a broadcast channel with no sender is a closed one — no bookkeeping to forget.
fn bridge(handle: &AppHandle, session: &Arc<VaultSession>) {
    let mut events = session.subscribe_events();
    let sink = handle.clone();
    let watched = session.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let _ = sink.emit("ingest://event", &event);
                }
                // A window that fell behind is a window still there. Ending the loop here is what left the
                // status line frozen at whatever it last showed — including through a 295 MB model download
                // that had plenty to say. `Closed` is the only real end.
                Err(error) if ipc::bridge_stays(&error) => {
                    let missed = match &error {
                        tokio::sync::broadcast::error::RecvError::Lagged(n) => *n,
                        _ => 0,
                    };
                    watched.note_events_lagged(missed);
                    continue;
                }
                Err(_) => break,
            }
        }
    });

    let mut changes = session.subscribe_changes();
    let sink = handle.clone();
    tauri::async_runtime::spawn(async move {
        while let Ok(rel) = changes.recv().await {
            let _ = sink.emit("vault://changed", json!({ "rel": rel }));
        }
    });

    // Live backend activity for the diagnostics drawer. Lagging is survivable and said so: a ring that overflowed
    // while the drawer was closed still shows its own history on open, so dropping rows here loses nothing but
    // duplicates. Killing the pump on lag would silently stop the screen mid-run, which is the failure this whole
    // feature exists to prevent.
    let mut rows = session.trace_events();
    let sink = handle.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match rows.recv().await {
                Ok(row) => {
                    let _ = sink.emit("trace://row", &row);
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// Say what is wrong with np, if anything is. Called at startup and asked about by the window as well.
pub async fn announce_np(handle: &AppHandle) {
    let app = handle.state::<App>();
    let _ = app.np_pair().await;
    // Read it and put the guard down in one statement. Written as `if let Some(p) = self.lock().clone()`,
    // the guard is a temporary that outlives the block, and its borrow of the managed state outlives `app` —
    // which only shows up when something actually compiles this file.
    let problem = { guarded(&app.problem).clone() };
    if let Some(payload) = problem {
        let _ = handle.emit("np://missing", payload);
    }
}

#[tauri::command]
pub fn registry_info(app: State<'_, App>) -> RegistryInfo {
    let recent = app.store.load().into_iter().map(|entry| entry.path.display().to_string()).collect();
    let consent = app.store.last_opened().map(|path| app.store.consent(&path)).unwrap_or(Consent::Undecided);
    RegistryInfo { recent, consent }
}

#[tauri::command]
pub fn np_status(app: State<'_, App>) -> Option<NpMissingPayload> {
    guarded(&app.problem).clone()
}

/// What the About panel shows: both versions, which np file this run is actually talking to, and where Jott
/// keeps its files. The payload — including the block of text behind "Copy details" — is built in the core
/// (`jott_core::about`), where its wording has tests; there is nothing to decide here but which facts to hand
/// over. `np_pair` asks once per run and remembers, so opening the panel does not start another child.
///
/// Tauri insists that an async command taking a reference answers with a `Result`, so an error type comes
/// along for the ride even though nothing here can fail: every fact is already in memory once `np_pair` has
/// asked, and a panel that could not open would be a worse lie than one showing "not asked yet".
#[tauri::command]
pub async fn app_info(app: State<'_, App>) -> Result<AboutInfo, IpcError> {
    let (source, info) = app.np_pair().await;
    let problem = guarded(&app.problem).clone();
    Ok(jott_core::about::about(
        env!("CARGO_PKG_VERSION"),
        Some(&source),
        Some(&info),
        problem.as_ref(),
        &app.data,
        &app.journal.path(),
    ))
}

/// What the diagnostics drawer opens with. Built from memory and a warm digest cache, so opening it never waits
/// on np — and never starts it (§4: the screen people reach for when the backend is unwell must not itself need
/// the backend).
#[tauri::command]
pub async fn diagnostics(app: State<'_, App>) -> Result<Diagnostics, IpcError> {
    Ok(app.current()?.diagnostics().await)
}

// ---- versions and sync: each one call into `VaultSession`, which runs git on a blocking thread ----

#[tauri::command]
pub async fn history_status(app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_status().await
}

#[tauri::command]
pub async fn history_check_git(app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_check_git().await
}

#[tauri::command]
pub async fn history_set_git_path(path: Option<String>, app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_set_git_path(path).await
}

#[tauri::command]
pub async fn history_enable(app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_enable().await
}

#[tauri::command]
pub async fn history_disable(app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_disable().await
}

#[tauri::command]
pub async fn history_set_identity(name: String, email: String, app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_set_identity(name, email).await
}

#[tauri::command]
pub async fn history_set_options(
    quiet_secs: u64,
    sync_on_open_close: bool,
    app: State<'_, App>,
) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_set_options(quiet_secs, sync_on_open_close).await
}

#[tauri::command]
pub async fn history_version_now(app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_version_now().await
}

#[tauri::command]
pub async fn history_versions(rel: String, app: State<'_, App>) -> Result<Vec<Version>, IpcError> {
    app.current()?.history_versions(rel).await
}

#[tauri::command]
pub async fn history_version_text(id: String, rel: String, app: State<'_, App>) -> Result<String, IpcError> {
    app.current()?.history_version_text(id, rel).await
}

#[tauri::command]
pub async fn history_restore(
    rel: String,
    id: String,
    version_rel: String,
    app: State<'_, App>,
) -> Result<WriteResult, IpcError> {
    app.current()?.history_restore(rel, id, version_rel).await
}

#[tauri::command]
pub async fn history_connect(url: String, app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_connect(url).await
}

#[tauri::command]
pub async fn history_disconnect(app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_disconnect().await
}

#[tauri::command]
pub async fn history_sync(app: State<'_, App>) -> Result<HistoryStatus, IpcError> {
    app.current()?.history_sync().await
}

#[tauri::command]
pub fn list_vault(app: State<'_, App>) -> Result<VaultListing, IpcError> {
    app.current()?.listing()
}

#[tauri::command]
pub async fn open_vault(path: String, handle: AppHandle, app: State<'_, App>) -> Result<VaultListing, IpcError> {
    app.open(&handle, Path::new(&path)).await
}

#[tauri::command]
pub fn read_note(rel: String, app: State<'_, App>) -> Result<NoteContent, IpcError> {
    app.current()?.read_note(&rel)
}

#[tauri::command]
pub fn save_note(rel: String, text: String, app: State<'_, App>) -> Result<WriteResult, IpcError> {
    app.current()?.save_note(&rel, &text)
}

#[tauri::command]
pub fn create_note(rel: String, app: State<'_, App>) -> Result<WriteResult, IpcError> {
    app.current()?.create_note(&rel)
}

#[tauri::command]
pub fn create_folder(rel: String, app: State<'_, App>) -> Result<(), IpcError> {
    app.current()?.create_folder(&rel)
}

/// The tasks np stored at its last scan, filtered (np 0.9.0). An older np answers `npTooOld`.
#[tauri::command]
pub async fn list_items(query: ItemsQuery, app: State<'_, App>) -> Result<ItemsDto, IpcError> {
    app.current()?.items(query).await
}

/// Today's daily file, created with the last day's open tasks on first open. `today` is the window's local date.
#[tauri::command]
pub async fn open_today(today: String, app: State<'_, App>) -> Result<TodayOutcome, IpcError> {
    app.current()?.open_today(&today).await
}

#[tauri::command]
pub fn new_day_note(today: String, title: Option<String>, app: State<'_, App>) -> Result<String, IpcError> {
    app.current()?.new_day_note(&today, title.as_deref())
}

#[tauri::command]
pub fn set_task_done(rel: String, line: u64, text: String, done: bool, app: State<'_, App>) -> Result<WriteResult, IpcError> {
    app.current()?.set_task_done(&rel, line, &text, done)
}

/// The one command whose cost grows with the size of the vault rather than with what the person just did: a
/// rename opens every note to answer "what refers to this?" (§18.7) before it moves one file.
///
/// A non-`async` command is resolved inline wherever the IPC message was handled — `tauri-macros` wraps it with
/// `body_blocking`, which runs the body on the calling context rather than handing it to the async runtime — so
/// until now that scan ran on the thread that paints, with nothing on screen to say work was happening. Async plus
/// `spawn_blocking` puts it on the blocking pool: the window keeps painting, and a vault of a few thousand notes
/// (plus whatever Windows' antivirus does per opened file) no longer freezes it.
///
/// What the front end depends on is unchanged: the reply still arrives after the move, and the watcher-driven
/// refresh still follows it. `save_note`, `create_note` and `delete_entry` stay synchronous deliberately — each
/// touches one file, so moving them would add a handoff and buy nothing.
#[tauri::command]
pub async fn rename_entry(from: String, to: String, app: State<'_, App>) -> Result<RenameOutcome, IpcError> {
    // The session is taken out here rather than inside the closure: `State` borrows the managed value for the
    // request's lifetime, and a blocking task must own everything it touches. `Arc` is what makes that cheap.
    let session = app.current()?;
    // Kept for the refusal path: `to` moves into the blocking closure, and a join failure still has to name the
    // note the person asked about. (CI found this: borrowing `to` after the move is E0382, and nothing on this box
    // can compile the shell to tell me before push.)
    let asked_for = to.clone();
    tauri::async_runtime::spawn_blocking(move || session.rename_entry(&from, &to))
        .await
        .map_err(|e| IpcError::io(&asked_for, e))?
}

#[tauri::command]
pub fn move_entry(from: String, to: String, app: State<'_, App>) -> Result<(), IpcError> {
    app.current()?.move_entry(&from, &to)
}

#[tauri::command]
pub fn delete_entry(rel: String, app: State<'_, App>) -> Result<String, IpcError> {
    app.current()?.delete_entry(&rel)
}

#[tauri::command]
pub fn mirror_buffer(rel: String, text: String, app: State<'_, App>) -> Result<(), IpcError> {
    app.current()?.mirror_buffer(&rel, &text)
}

#[tauri::command]
pub fn discard_mirror(rel: String, app: State<'_, App>) -> Result<(), IpcError> {
    app.current()?.discard_mirror(&rel)
}

#[tauri::command]
pub async fn search_vault(
    query: String,
    limit: u8,
    prefix: bool,
    mode: String,
    rerank: bool,
    app: State<'_, App>,
) -> Result<SearchResults, IpcError> {
    // The label is checked in core rather than here: the verdict and the request belong to the same code, and this
    // file's job stays "carry it".
    app.current()?.search(&query, limit, prefix, &mode, rerank).await
}

/// The ranking model's standing for the open folder: can this np rerank, are the bytes here, is a download running,
/// and where to get the file by hand.
#[tauri::command]
pub async fn reranker_status(app: State<'_, App>) -> Result<RerankerStatus, IpcError> {
    Ok(app.current()?.reranker_status().await)
}

/// Start downloading the ranking model if np says it is missing. Answers at once; the download runs on.
#[tauri::command]
pub async fn prepare_reranker(app: State<'_, App>) -> Result<RerankerStatus, IpcError> {
    Ok(app.current()?.prepare_reranker().await)
}

/// Settings → Models' embedding row.
#[tauri::command]
pub async fn embedding_model(app: State<'_, App>) -> Result<EmbeddingModelStatus, IpcError> {
    Ok(app.current()?.embedding_model().await)
}

/// Settings → Models' Download button for the embedding model. Answers at once; the download runs on.
#[tauri::command]
pub async fn download_embedding_model(app: State<'_, App>) -> Result<EmbeddingModelStatus, IpcError> {
    Ok(app.current()?.download_embedding_model().await)
}

/// Settings → Models' Cancel button. `which` is `embedding` or `reranker`.
#[tauri::command]
pub fn cancel_model_download(which: String, app: State<'_, App>) -> Result<(), IpcError> {
    app.current()?.cancel_model_download(&which);
    Ok(())
}

/// Hand np a ranking model the person downloaded themselves; np checks it against the pinned digest.
#[tauri::command]
pub async fn install_reranker(path: String, app: State<'_, App>) -> Result<RerankerStatus, IpcError> {
    Ok(app.current()?.install_reranker(Path::new(&path)).await)
}

/// How many top results the ranking model reorders — np's `[search] rerank_top_n`.
#[tauri::command]
pub fn set_rerank_top_n(n: i64, app: State<'_, App>) -> Result<(), IpcError> {
    app.current()?.set_rerank_top_n(n)
}

#[tauri::command]
pub fn ingest_all(app: State<'_, App>) -> Result<(), IpcError> {
    app.current()?.ingest_all();
    Ok(())
}

/// "Is setting embeddings up still on the table?" The window asks when it wants to offer the question again
/// after an earlier no, and gets `null` when there is nothing to offer — either the bytes are already on disk
/// or np was already told yes. Asked here rather than guessed in the webview because only the queue can ask
/// np what it actually has.
#[tauri::command]
pub async fn embeddings_offer(app: State<'_, App>) -> Result<Option<ConsentOffer>, IpcError> {
    Ok(Some(app.current()?.embeddings_offer().await).flatten())
}

/// What the consent card should say: which np setting is still short of vectors, and the lines that would close
/// it. Read from np's config here rather than reasoned about in the webview — the file is the fact, and a second
/// copy of the rule in TypeScript is a second place to be wrong.
#[tauri::command]
pub fn embeddings_help(app: State<'_, App>) -> Result<ConsentHelp, IpcError> {
    Ok(app.current()?.embeddings_help())
}

/// The status line's model dot: configured, downloaded, and whether this folder uses it — three questions, three
/// different sources, all of them note-processor's answers rather than the webview's guesses.
#[tauri::command]
pub async fn embeddings_status(app: State<'_, App>) -> Result<EmbeddingsStatus, IpcError> {
    Ok(app.current()?.embeddings_status().await)
}

/// The consent prompt's two buttons. The queue writes np's config; the registry remembers the answer for
/// the next launch (§8, §12).
#[tauri::command]
pub async fn set_consent(granted: bool, app: State<'_, App>) -> Result<ConsentAnswerDto, IpcError> {
    let session = app.current()?;
    // The answer goes to np over the pipe, and what np said comes back to the window: the card quotes it rather than
    // describing the file from memory.
    let receipt = session.answer_consent(granted).await;
    app.store
        .set_consent(session.vault(), if granted { Consent::Granted } else { Consent::Declined })
        // The registry's sentence, unchanged: it already names the folder and what is wrong with it.
        .map_err(IpcError::from)?;
    Ok(ConsentAnswerDto::from(receipt))
}

/// Asked when the window closes, so a save that was in the queue gets its pass (§11). Bounded by the
/// queue's own cap: closing never waits for a model.
///
/// This is the webview's door, and since issue #1 it is no longer the only one: `close_for_quit` below runs the
/// same core body from the event loop, which is what actually happens when somebody closes the window. The two
/// share one implementation precisely so the copy in this file cannot drift from the one the headless suite covers.
#[tauri::command]
pub async fn flush_on_close(app: State<'_, App>) -> Result<(), IpcError> {
    // Taken out of the mutex first: a guard held across an `await` would sit on the whole shell while np
    // finishes what it was asked to do. Taken rather than cloned because this means *leaving* — a second
    // close-out after this one has nothing left to ask.
    let session = { guarded(&app.session).take() };
    let warm = { guarded(&app.warm).take() };
    jott_core::ipc::flush_on_quit(session, warm).await;
    Ok(())
}

/// The quit path: §11's close-out run from the shell's own event loop, where there is a thread to wait on.
///
/// Called from `RunEvent::ExitRequested`, which Tauri emits when the last window is destroyed and then waits for
/// this callback to return before it leaves the loop (`tauri-runtime-wry-2.12.3/src/lib.rs:4255-4270`). That is
/// what makes it the only reliable place for this: an `invoke` fired from a webview unload hook may never reach
/// Rust at all, which is why `Editor.svelte`'s `pagehide` handler saves through `save_note` and nothing ever
/// promised more than that (§11).
///
/// Bounded by what it awaits, not by a timer of its own: the queue's cap for a pass in flight, two seconds on the
/// pool, 500 ms on an unclaimed child. A stuck np can slow somebody's quit by those few seconds and no further —
/// pinned by `quitting_never_waits_for_a_model_that_is_still_thinking`.
pub fn close_for_quit(handle: &AppHandle) {
    let Some(app) = handle.try_state::<App>() else { return };
    // Take, don't clone: whatever is left to shut down is shut down once. A second call — a restart, say, which
    // asks for exit again — finds both slots empty and returns without asking anything of anything.
    let session = guarded(&app.session).take();
    let warm = guarded(&app.warm).take();
    if session.is_none() && warm.is_none() {
        return;
    }
    // Written before the wait, not after: if the machine pulls the plug mid-drain, the log at least says Jott was
    // asked to leave and what it still held.
    let _ = app.journal.record_local(
        &LocalRecord::new("quit").with_detail(format!(
            "close-out: vault {}, np child {}",
            if session.is_some() { "open" } else { "none" },
            if warm.is_some() { "warm" } else { "none" }
        )),
    );
    tauri::async_runtime::block_on(jott_core::ipc::flush_on_quit(session, warm));
}

// The commands above are the whole surface, and `main.rs` registers them by name. `src/lib/ipc.ts` is the
// other half of that list: a name added on one side only shows up as `Command not found` in the window, so
// keep the two in step — the payload *shapes* they share are pinned by `crates/jott-core/tests/ipc_surface.rs`.

// ---- Settings → Models' embedding server: one call into `jott_core::embed_server`, then the open folder is told. ----

fn embed_server_view(app: &App) -> EmbedServerView {
    app.current()
        .ok()
        .and_then(|session| session.embed_server_view())
        .unwrap_or_else(|| EmbedServerView::without_folder(app.embed_server.status()))
}

fn as_chat_failure(error: IpcError) -> ChatFailure {
    ChatFailure { kind: "np", message: error.message, hosts: Vec::new() }
}

#[tauri::command]
pub fn embed_server_status(app: State<'_, App>) -> EmbedServerView {
    embed_server_view(&app)
}

/// Saves the settings. While np is using the server, np is told the new model, width and prefixes too, which makes it
/// embed every note again; the window says so before it calls this.
#[tauri::command]
pub async fn embed_server_save(settings: EmbedServerSettings, app: State<'_, App>) -> Result<EmbedServerView, ChatFailure> {
    app.embed_server.save_settings(settings)?;
    if let Ok(session) = app.current() {
        if session.embed_server_view().is_some_and(|v| v.in_use && v.status.ready) {
            session.use_embed_server(true).await.map_err(as_chat_failure)?;
        } else {
            session.refresh_remote().await;
        }
    }
    Ok(embed_server_view(&app))
}

/// Saves the token, or removes it when `token` is null or blank. It goes straight to the credential store.
#[tauri::command]
pub async fn embed_server_set_token(token: Option<String>, app: State<'_, App>) -> Result<EmbedServerView, ChatFailure> {
    app.embed_server.set_token(token.as_deref())?;
    if let Ok(session) = app.current() {
        session.refresh_remote().await;
    }
    Ok(embed_server_view(&app))
}

/// Embeds the fixed word `test` and answers the width of the server's vectors.
#[tauri::command]
pub async fn embed_server_test(base: String, model: String, token: Option<String>, app: State<'_, App>) -> Result<u32, ChatFailure> {
    app.embed_server.test(&base, &model, token.as_deref()).await
}

/// *Use this server* (`on: true`) and *Stop using it* (`on: false`).
#[tauri::command]
pub async fn embed_server_use(on: bool, app: State<'_, App>) -> Result<EmbedServerView, IpcError> {
    app.current()?.use_embed_server(on).await?;
    Ok(embed_server_view(&app))
}

/// The consent card's *Allow*: note text from the open folder may go to the server's host.
#[tauri::command]
pub async fn embed_server_allow(app: State<'_, App>) -> Result<EmbedServerView, IpcError> {
    app.current()?.allow_embed_server().await?;
    Ok(embed_server_view(&app))
}

// ---- Chat: each command is one call into `jott_core::chat::ChatService`. ----

fn slot(label: &str) -> Result<Slot, ChatFailure> {
    Slot::from_label(label).ok_or_else(|| ChatFailure { kind: "badSlot", message: format!("no token slot called {label}"), hosts: Vec::new() })
}

fn no_vault_failure() -> ChatFailure {
    ChatFailure { kind: "noVault", message: IpcError::no_vault().message, hosts: Vec::new() }
}

#[tauri::command]
pub fn chat_status(app: State<'_, App>) -> ChatStatus {
    app.chat.status()
}

#[tauri::command]
pub fn chat_save_settings(settings: ChatSettingsDto, app: State<'_, App>) -> Result<ChatStatus, ChatFailure> {
    app.chat.save_settings(settings)
}

/// Saves a token, or removes it when `token` is null or blank. The token goes straight to the credential store.
#[tauri::command]
pub fn chat_set_token(slot: String, token: Option<String>, app: State<'_, App>) -> Result<ChatStatus, ChatFailure> {
    app.chat.set_token(self::slot(&slot)?, token.as_deref())
}

#[tauri::command]
pub async fn chat_test(
    slot: String,
    base: String,
    model: String,
    token: Option<String>,
    app: State<'_, App>,
) -> Result<Vec<String>, ChatFailure> {
    app.chat.test(self::slot(&slot)?, &base, &model, token.as_deref()).await
}

/// Remembers that note text from the open folder may go to these hosts.
#[tauri::command]
pub fn chat_allow(hosts: Vec<String>, app: State<'_, App>) -> Result<(), ChatFailure> {
    let session = app.current().map_err(|_| no_vault_failure())?;
    app.chat.allow(session.vault(), &hosts)
}

/// Asks about the open folder. Text and tool steps arrive as `chat://event` while the answer is written.
#[tauri::command]
pub async fn chat_send(
    question: String,
    mode: String,
    clock: Option<jott_core::chat::local::LocalTime>,
    handle: AppHandle,
    app: State<'_, App>,
) -> Result<TurnDto, ChatFailure> {
    let session = app.current().map_err(|_| no_vault_failure())?;
    let chat = app.chat.clone();
    chat.send(session, mode, question, clock.unwrap_or_default(), move |event| {
        let _ = handle.emit("chat://event", &event);
    })
    .await
}

#[tauri::command]
pub fn chat_stop(app: State<'_, App>) -> bool {
    app.chat.stop()
}

#[tauri::command]
pub fn chat_reset(app: State<'_, App>) {
    app.chat.reset()
}

/// The chat panel opened: let np start its search connection and load what a search needs while the person types.
/// Answers at once; the warm-up runs on and its outcome is not reported.
#[tauri::command]
pub fn chat_warm(app: State<'_, App>) {
    if let Ok(session) = app.current() {
        tauri::async_runtime::spawn(async move { session.warm_search().await });
    }
}

/// The person's answer to a change the model wants to make. `all` allows every further change in this chat.
#[tauri::command]
pub fn chat_approve(id: u64, allow: bool, all: bool, app: State<'_, App>) -> bool {
    app.chat.approve(id, allow, all)
}

/// Converts one note to the Open Knowledge Format with the chat model, suggesting a bundle subfolder path (or an
/// existing concept to merge into) when a vault is open. Nothing is written until the person accepts.
#[tauri::command]
pub async fn okf_convert(
    rel: String,
    text: String,
    files: Option<Vec<String>>,
    bundle: Option<String>,
    app: State<'_, App>,
) -> Result<OkfDraft, ChatFailure> {
    let now = now_ms();
    let files = files.unwrap_or_default();
    let chat = app.chat.clone();
    if let Ok(session) = app.current() {
        let root = session.vault().to_path_buf();
        let target_bundle = bundle
            .map(|b| b.trim().trim_matches('/').to_string())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| jott_core::okf::cluster::default_bundle_for(&root, Some(&rel)));
        let query = jott_core::okf::cluster::note_title(&rel, &text);
        let np_hits = match session.search(&query, 8, false, "hybrid", false).await {
            Ok(results) => results.hits.into_iter().map(|h| h.path).collect(),
            Err(_) => Vec::new(),
        };
        let (route, existing) = jott_core::okf::cluster::build_route_context(&root, &target_bundle, &rel, &text, &np_hits);
        return chat.convert_okf_routed(&rel, &text, &files, &route, &existing, now).await;
    }
    chat.convert_okf(&rel, &text, &files, now).await
}

#[tauri::command]
pub fn okf_cancel(app: State<'_, App>) -> bool {
    app.chat.cancel_okf()
}

/// The person accepted a converted note in the review: add their `verified` event, so the note counts as reviewed by a
/// person. Answers the text to save; nothing is written here.
#[tauri::command]
pub fn okf_verify(text: String, reviewer: String) -> Result<String, ChatFailure> {
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    jott_core::chat::okf::verify(&text, &reviewer, &jott_core::chat::local::rfc3339_utc(now_ms))
        .map_err(|message| ChatFailure { kind: "malformed", message, hosts: Vec::new() })
}

// ---- The editor: the rendered view, and the OKF fields of the note on screen. All pure: text in, text out. ----

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn okf_failure(message: String) -> ChatFailure {
    ChatFailure { kind: "malformed", message, hosts: Vec::new() }
}

/// The note as sanitised HTML for the reading and split views.
#[tauri::command]
pub fn render_markdown(text: String) -> jott_core::render::Rendered {
    jott_core::render::render(&text)
}

#[tauri::command]
pub fn okf_fields(text: String) -> jott_core::chat::okf_fields::Fields {
    jott_core::chat::okf_fields::fields(&text, now_ms())
}

/// The text with the panel's changes; the window puts it into the editor, which saves it the usual way.
#[tauri::command]
pub fn okf_set_fields(text: String, edits: Vec<jott_core::chat::okf_fields::FieldEdit>) -> Result<String, ChatFailure> {
    jott_core::chat::okf_fields::set_fields(&text, &edits).map_err(okf_failure)
}

#[tauri::command]
pub fn okf_make_concept(
    text: String,
    edits: Vec<jott_core::chat::okf_fields::FieldEdit>,
    author: Option<String>,
    rel: Option<String>,
    files: Option<Vec<String>>,
    verified: Option<bool>,
) -> Result<String, ChatFailure> {
    let at = jott_core::chat::local::rfc3339_utc(now_ms());
    let files = files.unwrap_or_default();
    let links = rel.as_deref().map(|rel| jott_core::chat::okf::Within { rel, files: &files });
    jott_core::chat::okf_fields::make_concept(&text, &edits, author.as_deref(), &at, links, verified.unwrap_or(false))
        .map_err(okf_failure)
}

/// The text to save when the person accepts a converted note. `reviewer` records their review too, only when they
/// ticked that; otherwise the note stays unverified, as everything a model wrote is until someone checks it.
#[tauri::command]
pub fn okf_accept(text: String, original: String, reviewer: Option<String>) -> Result<String, ChatFailure> {
    let at = jott_core::chat::local::rfc3339_utc(now_ms());
    jott_core::chat::okf::accept(&text, &original, reviewer.as_deref(), &at).map_err(okf_failure)
}

/// The note's `[[wikilinks]]` as standard Markdown links, and the ones that could mean more than one file.
#[tauri::command]
pub fn okf_convert_wikilinks(text: String, rel: String, files: Vec<String>) -> jott_core::chat::okf::Converted {
    jott_core::chat::okf::convert_wikilinks(&text, jott_core::chat::okf::Within { rel: &rel, files: &files })
}

/// The model's suggestion for a note's type, title, description and tags. The window asks first, naming the host.
#[tauri::command]
pub async fn okf_suggest_fields(rel: String, text: String, app: State<'_, App>) -> Result<jott_core::chat::okf::Suggestion, ChatFailure> {
    let types = match app.current() {
        Ok(session) => {
            let root = session.vault().to_path_buf();
            match jott_core::okf::bundle::bundle_for(&root, &rel) {
                Some(bundle) => jott_core::okf::import::existing(&root, &bundle.rel).1,
                None => jott_core::okf::import::existing(&root, rel.rsplit_once('/').map_or("", |(dir, _)| dir)).1,
            }
        }
        Err(_) => Vec::new(),
    };
    let chat = app.chat.clone();
    chat.suggest_okf_fields(&rel, &text, &types).await
}

// ---- OKF bundles: a folder in the vault with its own index.md and log.md. ----

fn vault_root(app: &App) -> Result<PathBuf, ChatFailure> {
    app.current().map(|s| s.vault().to_path_buf()).map_err(|_| okf_failure("Open a folder first.".to_string()))
}

fn today() -> String {
    jott_core::chat::local::rfc3339_utc(now_ms())[..10].to_string()
}

#[tauri::command]
pub fn okf_bundles(app: State<'_, App>) -> Result<Vec<jott_core::okf::bundle::Bundle>, ChatFailure> {
    Ok(jott_core::okf::bundle::find_bundles(&vault_root(&app)?))
}

#[tauri::command]
pub fn okf_bundle_init(bundle: jott_core::okf::bundle::NewBundle, app: State<'_, App>) -> Result<jott_core::okf::bundle::Bundle, ChatFailure> {
    jott_core::okf::bundle::init_bundle(&vault_root(&app)?, &bundle, &today()).map_err(okf_failure)
}

#[tauri::command]
pub fn okf_bundle_check(bundle: String, app: State<'_, App>) -> Result<jott_core::okf::bundle::Report, ChatFailure> {
    jott_core::okf::bundle::check_bundle(&vault_root(&app)?, &bundle, now_ms()).map_err(okf_failure)
}

#[tauri::command]
pub fn okf_bundle_refresh(bundle: String, app: State<'_, App>) -> Result<Vec<String>, ChatFailure> {
    jott_core::okf::bundle::refresh_indexes(&vault_root(&app)?, &bundle).map_err(okf_failure)
}

/// Reads documents for import on this machine. Files are read from disk; a URL is fetched directly, nothing else.
#[tauri::command]
pub async fn okf_import_read(paths: Vec<String>, urls: Vec<String>) -> Vec<jott_core::okf::import::Read> {
    jott_core::okf::import::read(paths, urls).await
}

/// The model's proposal for the documents read. The window asks first, naming the host. Nothing is written.
#[tauri::command]
pub async fn okf_import_propose(
    mut request: jott_core::okf::import::Request,
    app: State<'_, App>,
) -> Result<jott_core::okf::import::Proposal, ChatFailure> {
    let root = vault_root(&app)?;
    (request.existing, request.types) = jott_core::okf::import::existing(&root, &request.bundle);
    let chat = app.chat.clone();
    chat.propose_okf_import(&request, now_ms()).await
}

/// Writes the concepts the person accepted: new files only, the originals they cite, a log entry and the indexes.
#[tauri::command]
pub fn okf_import_write(accepted: jott_core::okf::import::Accepted, app: State<'_, App>) -> Result<jott_core::okf::import::Written, ChatFailure> {
    jott_core::okf::import::write(&vault_root(&app)?, &accepted, &today()).map_err(okf_failure)
}

#[tauri::command]
pub fn okf_bundle_concepts(bundle: String, app: State<'_, App>) -> Result<Vec<jott_core::okf::cluster::ExistingConcept>, ChatFailure> {
    Ok(jott_core::okf::cluster::scan_bundle_concepts(&vault_root(&app)?, &bundle).0)
}

#[tauri::command]
pub async fn okf_file_into_bundle(
    request: jott_core::okf::cluster::FileIntoBundleRequest,
    app: State<'_, App>,
) -> Result<jott_core::okf::cluster::FiledOutcome, ChatFailure> {
    let session = app.current().map_err(|_| okf_failure("Open a folder first.".to_string()))?;
    let day = today();
    let now = now_ms();
    tauri::async_runtime::spawn_blocking(move || session.okf_file_into_bundle(&request, &day, now))
        .await
        .map_err(|e| okf_failure(e.to_string()))?
        .map_err(okf_failure)
}

#[tauri::command]
pub fn okf_loose_notes(app: State<'_, App>) -> Result<Vec<jott_core::okf::cluster::LooseNote>, ChatFailure> {
    Ok(jott_core::okf::cluster::loose_notes(&vault_root(&app)?, &today()))
}

#[tauri::command]
pub async fn okf_cluster_propose(
    request: jott_core::okf::cluster::ClusterRequest,
    app: State<'_, App>,
) -> Result<jott_core::okf::cluster::ClusterProposal, ChatFailure> {
    let root = vault_root(&app)?;
    let prepared = jott_core::okf::cluster::prepare_cluster(&root, &request).map_err(okf_failure)?;
    let chat = app.chat.clone();
    chat.propose_okf_cluster(&prepared, now_ms()).await
}

#[tauri::command]
pub async fn okf_cluster_write(
    accepted: jott_core::okf::cluster::AcceptedCluster,
    app: State<'_, App>,
) -> Result<jott_core::okf::cluster::ClusterWritten, ChatFailure> {
    let session = app.current().map_err(|_| okf_failure("Open a folder first.".to_string()))?;
    let day = today();
    let now = now_ms();
    tauri::async_runtime::spawn_blocking(move || session.okf_write_cluster(&accepted, &day, now))
        .await
        .map_err(|e| okf_failure(e.to_string()))?
        .map_err(okf_failure)
}

#[tauri::command]
pub fn okf_stamp_generated(text: String, author: String) -> Result<String, ChatFailure> {
    let at = jott_core::chat::local::rfc3339_utc(now_ms());
    jott_core::chat::okf_fields::stamp_generated(&text, &author, &at).map_err(okf_failure)
}

// ---- Settings → Endpoints: one token for every endpoint, or one each. ----

fn token_failure(e: jott_core::llm::SecretError) -> ChatFailure {
    ChatFailure { kind: "secret", message: e.to_string(), hosts: Vec::new() }
}

/// Every np started from now on gets the embedding server's key as it reads after the change.
async fn tokens_changed(app: &App) {
    if let Ok(session) = app.current() {
        session.refresh_remote().await;
    }
}

#[tauri::command]
pub fn tokens_status(app: State<'_, App>) -> TokensStatus {
    app.tokens.status()
}

#[tauri::command]
pub async fn tokens_set_shared(on: bool, app: State<'_, App>) -> Result<TokensStatus, ChatFailure> {
    let status = app.tokens.set_shared(on).map_err(token_failure)?;
    tokens_changed(&app).await;
    Ok(status)
}

/// Saves the shared token, or removes it when `token` is null or blank. It goes straight to the credential store.
#[tauri::command]
pub async fn tokens_set_shared_token(token: Option<String>, app: State<'_, App>) -> Result<TokensStatus, ChatFailure> {
    use jott_core::llm::SecretStore;
    let result = match token.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(token) => app.tokens.set(Slot::Shared, token),
        None => app.tokens.remove(Slot::Shared),
    };
    result.map_err(token_failure)?;
    tokens_changed(&app).await;
    Ok(app.tokens.status())
}

// ---- Links, link-rewriting, vault images, tags, and Reveal in Explorer ----

#[tauri::command]
pub async fn list_links(rel: Option<String>, app: State<'_, App>) -> Result<jott_core::ipc::NoteLinksViewDto, IpcError> {
    app.current()?.list_links(rel.as_deref()).await
}

#[tauri::command]
pub async fn preview_relink(from: String, to: String, app: State<'_, App>) -> Result<jott_core::ipc::RelinkPlanDto, IpcError> {
    let session = app.current()?;
    let asked_for = to.clone();
    tauri::async_runtime::spawn_blocking(move || session.preview_relink(&from, &to))
        .await
        .map_err(|e| IpcError::io(&asked_for, e))?
}

#[tauri::command]
pub async fn apply_relink(edits: Vec<jott_core::ipc::LinkRewriteDto>, app: State<'_, App>) -> Result<Vec<String>, IpcError> {
    let session = app.current()?;
    tauri::async_runtime::spawn_blocking(move || session.apply_relink(&edits))
        .await
        .map_err(|e| IpcError::io("relink", e))?
}

#[tauri::command]
pub fn save_image_asset(name: String, base64: String, app: State<'_, App>) -> Result<jott_core::ipc::SavedImageDto, IpcError> {
    app.current()?.save_image_asset(&name, &base64)
}

#[tauri::command]
pub fn read_vault_image(rel: String, app: State<'_, App>) -> Result<jott_core::ipc::VaultImageDto, IpcError> {
    app.current()?.read_vault_image(&rel)
}

#[tauri::command]
pub async fn vault_index_extras(app: State<'_, App>) -> Result<jott_core::ipc::VaultIndexExtrasDto, IpcError> {
    let session = app.current()?;
    tauri::async_runtime::spawn_blocking(move || session.vault_index_extras())
        .await
        .map_err(|e| IpcError::io("vault", e))?
}

#[tauri::command]
pub fn resolve_entry_path(rel: Option<String>, app: State<'_, App>) -> Result<String, IpcError> {
    app.current()?.resolve_entry_path(rel.as_deref())
}
