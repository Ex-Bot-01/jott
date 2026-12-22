// The webview's side of the IPC surface. Types here mirror `apps/shell/src/ipc.rs`'s DTOs, and
// `crates/jott-core/tests/ipc_surface.rs` pins the serialized shape of every one of them, so a change on
// one side fails a test rather than showing up as `undefined` in the window.
//
// Reports from np (`ScanReport`, `EmbedReport`) keep np's own field spellings: they are np's documents,
// and §18 says to show np's words instead of a translation of them.

import { invoke } from '@tauri-apps/api/core'
import type { Downloading } from './downloadWatch'
// Named here too, so `ipc.Downloading` resolves: the window reads this payload through the module namespace.
export type { Downloading } from './downloadWatch'
import type { SearchMode } from './searchSettings'
import { listen } from '@tauri-apps/api/event'
import { confirm, open } from '@tauri-apps/plugin-dialog'
// The drawer's shapes live with the drawer (`lib/diagnostics.ts`), which pins them against the Rust key sets.
// Re-declaring them here would be a second copy of a contract nobody would keep.
import type { DiagnosticsSnapshot, TraceEvent } from './diagnostics'

export type StampState = 'Waiting' | 'Indexed' | 'Embedded' | { Refused: string }

export type EntryKind = 'Folder' | 'Note' | 'Image' | 'Attachment' | 'Generated'

export interface NodeEntry {
  rel: string
  kind: EntryKind
  size: number
  /** Milliseconds since the unix epoch, or null when the filesystem would not say. */
  mtimeMs: number | null
  /** The §9 marker's source. Null means this row has no index state to show, not that it waits. */
  state: StampState | null
}

export interface VaultListing {
  vault: string
  nodes: NodeEntry[]
  /** What the walk could not do, in words we did not invent: a folder that could not be read. */
  warnings: string[]
}

export interface NoteContent {
  rel: string
  text: string
  hash: string
  /** Bytes on disk when the buffer was filled, so an outside change is detectable (§14). */
  diskHash: string
  diskMtimeMs: number
  /** §18.13: a mirrored unsaved buffer newer than the file, replayed at launch. */
  /** §18.13's unsaved buffer from an earlier session. `hash` is what the buffer held when it was mirrored,
   * so "this is the text you already have on screen" is checkable rather than assumed. */
  mirrored?: { text: string; mtimeMs: number; hash: string }
  /** Jott may show this file and may not write it — true for what note-processor publishes at the vault root. The
   *  window shows a display rather than an editor, so nobody types into a buffer that would fail on save. */
  readonly?: boolean
}

export interface WriteResult {
  hash: string
  mtimeMs: number
}

export interface RenameOutcome {
  /** Notes whose text refers to what was renamed — detection only in M1 (§13). */
  incomingLinks: { src: string; line: number; target: string }[]
}

export interface SearchHit {
  path: string
  /** Absent when np returned no snippet. Its `[` `]` marks are np's own and are not escaped (§18.11). */
  snippet: string | null
  kind: string
  score: number
  bm25: number | null
  cosine: number | null
  /** Did this row match a word that was typed? `false` means np reached it by a **word beginning** (0.5.x,
      note-processor#6) and the row says so beside the snippet. `null` means np never word-tested it — a meaning-only
      hit — which is a different answer from a yes, and must not be rendered as one. */
  matchedExactly: boolean | null
  /** The ranking model's raw score for this hit (np 0.7.0), and its 1-based place before and after the reorder. All
      three `null` when the stage did not score this row — beyond the top N, a figure, or no stage ran. */
  rerankScore: number | null
  rerankRankBefore: number | null
  rerankRankAfter: number | null
  sourceNote?: string | null
  linkedNotes?: string[]
  linkedFrom?: number
}

/** What the rerank stage did with one answer. `reason` is np's token (`disabled`, `no-candidates`, …) or Jott's own
    `unavailable`, meaning np refused the explicit request (model not on disk yet) and the list is retrieval's order. */
export interface RerankInfo {
  ran: boolean
  reason: string | null
  /** np's sentence about a decline, byte for byte. */
  notice: string | null
  candidates: number
}

export interface SearchResults {
  hits: SearchHit[]
  /** np's own word for which half answered. Kept for the log and the drawer, never printed on its own: until
      0.4.0 it said `hybrid` for searches where only keywords ran (note-processor#5). */
  mode: string
  vectors: boolean
  offline: boolean
  reason: string | null
  /** The four keys np 0.4.0 added, all `null` from an older backend — "did not say", never "said no". */
  indexed: boolean | null
  keywordUsed: boolean | null
  semanticUsed: boolean | null
  /** np's sentence about this answer, byte for byte (§4): a refusal, a fetch, a workspace it never scanned. */
  notice: string | null
  /** Did np widen any term to word beginnings? `null` from an older backend with no such flag: "did not widen" and
      "did not say" are two different sentences to show somebody (§4). */
  prefixUsed: boolean | null
  /** Which words np widened, as it named them. The header may print these words and no others. */
  prefixTerms: string[]
  /** What the ranking model did with this list. `null` from an np that has no rerank stage (before 0.7.0). */
  rerank: RerankInfo | null
}

/** np's `models.list` cannot report an artifact size in 0.3.1, so `bytes` is null until something does. */
export type IngestEvent =
  | {
      working: {
        phase: string
        /** Bytes while np is fetching, chunks while it embeds or writes — the same counter np puts in the line. */
        done: number
        total: number | null
        /** Which of several model files is arriving. Both null when np sent no member keys, and when it says the
            model has one file: `1 of 1` would be a fact nobody needed. */
        memberIndex: number | null
        memberCount: number | null
      }
    }
  | { indexed: ScanReport }
  | { embedded: EmbedReport }
  | { behind: { reason: StateReason; retryInMs: number } }
  | { needsConsent: { modelId: string | null; bytes: number | null; dataDir: string } }
  /** np embeds with a server and this folder has not been allowed to send it note text. `host` is null when np's
      settings name a server and Jott has none set up. */
  | { needsServerConsent: { host: string | null; place: Place | null } }
  | { refused: { message: string } }
  | { disabled: { key: string | null; modelId: string | null; hint: string | null } }

export type StateReason = 'offline' | { locked: { waitedMs: number } }

/** np's own record of a model it downloaded: which one, and how big in total — `null` when any member announced no
    size, because half a total is not a total. What np also reports (per-member digests, origin) stays unread: nothing
    on screen uses it, and a field nobody reads is a field nobody checks. */
export interface FetchedRecord {
  id: string
  bytesTotal: number | null
}

export interface ScanReport {
  added: number
  modified: number
  moved: number
  removed: number
  unchanged: number
  skipped: string[]
  notes: number
  unresolved_links: number
  unresolved_targets: string[]
  index_files: string[]
  elapsed_ms: number
  upgrade_orphans: string | null
  merged_notes: string | null
  recorded_upgrade_orphans: string | null
  recorded_merged_notes: string | null
  unindexable: { unreadable: number; unkeyable: number; duplicates: number; ambiguous: number; names: string[] } | null
}

export interface EmbedReport {
  model: string | null
  chunks_seen: number
  current: number
  embedded: number
  refused_budget: number
  busy_gap: number
  errors: number
  images_seen: number
  images_embedded: number
  images_refused: number
  images_pruned: number
  images_unchecked: number
  images_sweep_ran: boolean
  image_refusals: { path: string; class: string }[]
  verification: string
  offline: boolean
  /** The model this run downloaded, when it downloaded one. `null` is the ordinary case. */
  fetched: FetchedRecord | null
}


/** What the shell emits when np cannot be found or is too old, with np's install instructions attached. */
export interface NpMissingPayload {
  message: string
  installHint: string
}

export interface VaultChanged {
  rel: string
}

/** The error every command returns in place of a result. `kind` is for branching; `message` is shown. */
export interface IpcError {
  // camelCase because that is how `ErrorKind` serialises. `ipc_surface.rs` pins every spelling on the Rust side and
  // `ipc.test.ts` reads that same source and compares it to the union below, so a new kind cannot arrive here as
  // an unlisted string — which is what a silent fall-through looks like from the inside.
  kind:
    | 'escapesRoot'
    | 'notFound'
    | 'alreadyExists'
    | 'intoItself'
    | 'tooLarge'
    | 'notUtf8'
    | 'npGenerated'
    /** A name Jott will not write: a Windows device stem (`nul`, `aux`, `com1`), where the bytes would go to the
     *  device and the save would still report success. Refused on every platform, so the sentence has to arrive. */
    | 'reservedName'
    | 'noVault'
    | 'npGone'
    /** np answered and Jott could not read the answer — a report missing a key. Its own kind because `npGone` tells
     *  someone to install a program that is running, which is the v0.0.6 mistake all over again (issue #11). */
    | 'npShape'
    | 'npRefused'
    | 'npTooOld'
    /** Jott was asked for a search mode it cannot spell to note-processor. Its own verdict, raised at the boundary:
     *  the two sides are different languages with no compiler between them, so an unknown label has to come back as a
     *  sentence naming what is accepted rather than as a quiet `hybrid`. */
    | 'badMode'
    /** No git Jott can use — none installed, the one chosen in Settings does not run, or it is too old. */
    | 'gitMissing'
    /** A tick on the start page found its line no longer saying what np indexed; nothing was written. */
    | 'changedOnDisk'
    /** A versions or sync step did not happen; the message is git's sentence or Jott's reason. */
    | 'history'
    | 'io'
  message: string
}

/** What the registry remembers, beside the tree: the recents menu and the consent decision (§12). */
export interface RegistryInfo {
  recent: string[]
  /** Lower case because that is how the registry file has always spelled it (Task 6): one decision, one spelling. */
  consent: 'undecided' | 'granted' | 'declined'
}

/** What the About panel shows. Built in Rust (`jott_core::about`) so its wording has tests; the front end
 * only draws it, which is also why `diagnostics` arrives as a finished block of text. */
export interface NpReport {
  found: boolean
  version?: string
  /** `bundled`, `$NP_PATH` or `$PATH` — the three places Jott looks, spelled as a person would set them. */
  source?: string
  path?: string
  problem?: string
  hint?: string
}

export interface AboutInfo {
  jottVersion: string
  np: NpReport
  dataDir: string
  logPath: string
  repoUrl: string
  releasesUrl: string
  docsUrl: string
  diagnostics: string
}

export const listVault = () => invoke<VaultListing>('list_vault')
export const registryInfo = () => invoke<RegistryInfo>('registry_info')
/** Both versions and the np file this run is talking to; asks np at most once per run. */
export const appInfo = () => invoke<AboutInfo>('app_info')
export const openVault = (path: string) => invoke<VaultListing>('open_vault', { path })
/**
 * The native folder picker, asked from the webview. `null` is a cancelled dialog (§9's empty state then
 * stays as it was). Picking is the front end's job — one fewer command, and the plugin's own dialog runs
 * without anything of ours blocking a worker thread waiting for it.
 */
export async function pickVault(): Promise<VaultListing | null> {
  const picked = await open({ directory: true, title: 'Open a notes folder' })
  if (typeof picked !== 'string') return null
  return openVault(picked)
}
export const readNote = (rel: string) => invoke<NoteContent>('read_note', { rel })
export const saveNote = (rel: string, text: string) => invoke<WriteResult>('save_note', { rel, text })
export const createNote = (rel: string) => invoke<WriteResult>('create_note', { rel })
/**
 * What a command whose whole answer is "it happened" resolves to. `Ok(())` crosses the wire as `null`, and `null` is
 * what `App`'s `call()` hands back for a *failure* — so a void command that answers honestly arrives indistinguishable
 * from a refused one. Every successful folder creation then skipped the refresh that would have shown it, which is how
 * "+ folder → nothing happens" reached a tester's screen. Wrapping once here keeps the distinction where it belongs.
 */
export type Done = 'done'
async function completed<T>(what: Promise<T>): Promise<Done> {
  await what
  return 'done'
}

export const createFolder = (rel: string) => completed(invoke<void>('create_folder', { rel }))
export const renameEntry = (from: string, to: string) => invoke<RenameOutcome>('rename_entry', { from, to })
export const deleteEntry = (rel: string) => invoke<string>('delete_entry', { rel })
export const moveEntry = (from: string, to: string) => completed(invoke<void>('move_entry', { from, to }))
/** Mirror text the editor holds but has not written (§18.13). Autosave calls this on its own tick. */
export const mirrorBuffer = (rel: string, text: string) => completed(invoke<void>('mirror_buffer', { rel, text }))
/** §18.13's "Discard it": without this the draft would reappear next time the note is opened. */
export const discardMirror = (rel: string) => completed(invoke<void>('discard_mirror', { rel }))
/** Ask note-processor. `prefix` (the "match word beginnings" toggle) and `mode` (which engine matches) are sent every
 *  time rather than omitted: both change what the query *means*, and leaving either out hands the decision to a
 *  default in another process — which is how a search ends up answering a question nobody asked. */
export const searchVault = (query: string, limit: number, prefix: boolean, mode: SearchMode, rerank: boolean) =>
  invoke<SearchResults>('search_vault', { query, limit, prefix, mode, rerank })
export const ingestAll = () => completed(invoke<void>('ingest_all'))

/** One task np stored (np 0.9.0 `items.list`). `anchor` is the `^t-…` ID without its caret; `parentLine` is the line
 *  of the open item it sits under in the same note. `date` is the note's day — written in it (`frontmatter`,
 *  `filename`) or only guessed from the file's time (`mtime`). */
export interface Item {
  path: string
  title: string | null
  line: number
  text: string
  state: 'open' | 'done' | 'paused'
  anchor: string | null
  depth: number
  parentLine: number | null
  date: string
  dateSource: 'frontmatter' | 'filename' | 'mtime'
}

export interface Items {
  /** `false` when nobody has scanned this folder yet — then an empty list says nothing about what is open. */
  indexed: boolean
  total: number
  truncated: boolean
  items: Item[]
}

/** np's filter. Absent fields are "no filter". */
export interface ItemsQuery {
  state?: Item['state'][]
  since?: string
  until?: string
  prefix?: string
  exclude?: string[]
  anchor?: string
  limit?: number
}

/** What opening today did. `untagged` counts carried tasks whose original line had changed, so no ID went onto it. */
export interface TodayOutcome {
  rel: string
  created: boolean
  carriedFrom: string | null
  carried: number
  tagged: number
  untagged: number
}

export const listItems = (query: ItemsQuery = {}) => invoke<Items>('list_items', { query })
/** `today` is the window's local date, `YYYY-MM-DD`: the day a person means is the day on their own clock. */
export const openToday = (today: string) => invoke<TodayOutcome>('open_today', { today })
export const newDayNote = (today: string, title: string | null) => invoke<string>('new_day_note', { today, title })
/** `text` is what np reported for that line; a line that no longer says it is refused as `changedOnDisk`. */
export const setTaskDone = (rel: string, line: number, text: string, done: boolean) =>
  invoke<WriteResult>('set_task_done', { rel, line, text, done })
/** What np answered when the consent button was pressed (`ConsentAnswerDto` in Rust). The four words of `autoFetch`
 *  are the whole difference between "the guardrail is down" and "Jott could not lower it", so they travel as data. */
export interface ConsentOutcome {
  granted: boolean
  /** np's refusal sentence, byte for byte. Non-null means np did not do the thing. */
  npRefused: string | null
  /** Which settings np moved itself, in the order it named them. Empty after an accepted yes: already recorded. */
  changed: string[]
  provider: string | null
  /** The model np kept in mind. A decline keeps naming it — revoking permission is not erasing a choice. */
  model: string | null
  /** The file np says it wrote. Null means np did not say, which is not the same as "the file you would guess". */
  persistedTo: string | null
  fetchBytes: number | null
  autoFetch: 'written' | 'untouched' | 'noConfigPath' | 'failed'
  /** The sentence naming the file when `autoFetch` is `failed`. */
  autoFetchError: string | null
}

export const setConsent = (granted: boolean) => invoke<ConsentOutcome>('set_consent', { granted })

/** Whether setting embeddings up is still on the table: np's model id and folder when it can name them, and
    `null` when there is nothing to offer (`ConsentOffer` mirrors `jott_core::ingest::queue::ConsentOffer`). */
export type ConsentOffer = { modelId: string | null; bytes: number | null; dataDir: string }
export const embeddingsOffer = () => invoke<ConsentOffer | null>('embeddings_offer')

/** Why vectors still do not exist, in np's own terms. Everything here is read back out of np's config: which
    setting is short, the lines that would close it, and what `auto_fetch` says today. Note what is missing —
    there is no field claiming Jott wrote any of it, because presence in someone's file proves only presence. */
export interface ConsentHelp {
  gap: 'providerMissing' | 'modelMissing' | 'providerOther' | 'configUnreadable' | 'ready'
  provider: string | null
  modelId: string | null
  linesToAdd: string[]
  configPath: string | null
  autoFetch: boolean | null
}
export const embeddingsHelp = () => invoke<ConsentHelp>('embeddings_help')

/** What note-processor said about the model behind this folder. Every `null` is "nobody said", never "no" — the dot's
    fifth state exists because a folder whose np did not answer is not a folder with embeddings switched off. */
export interface ModelStatus {
  /** np's `embeddings.provider`, quoted as written (`"none"` is what `embeddings.disable` writes). */
  provider: string | null
  /** A fetch np says is running for this folder, from its marker file. `null`: no marker, or nobody answered —
      which is why the banner needs movement to appear rather than trusting one reading (`lib/downloadWatch.ts`). */
  downloading: Downloading | null
  modelId: string | null
  present: boolean | null
  bytesTotal: number | null
  /** np's settings file will not parse. `provider: null` alone cannot say so — an absent key and a broken file look
      identical, and they need opposite advice. */
  configUnreadable: boolean
  /** np's own sentence for a models directory it could not list, when it sent one. */
  modelsDirError: string | null
}
export const embeddingsStatus = () => invoke<ModelStatus>('embeddings_status')

/** Where to download the ranking model by hand, and the digest note-processor will check it against. */
export interface ManualDownload {
  url: string
  fileName: string
  sha256: string
  bytes: number
}

/** The ranking model's standing for the open folder (np 0.7.0). Every `null` is "nobody said". */
export interface RerankerStatus {
  /** This np has the rerank stage (0.7.0+, built with its model runtime). */
  supported: boolean
  npVersion: string
  modelId: string
  /** The file is on disk at the pinned size. `null`: np was not asked or did not answer. */
  present: boolean | null
  /** np's own words for the file (`absent`, `present, size matches the pin`, …). */
  state: string | null
  /** np's fetch marker for the reranker, when there is one. */
  downloading: Downloading | null
  /** `fetching` or `installing` while a child Jott started is running. */
  busy: string | null
  /** The last fetch or install that failed, in np's words. */
  error: string | null
  manual: ManualDownload
  /** np's `[search] rerank_top_n` as its config states it; `null` means np's default (`topNDefault`) applies. */
  topN: number | null
  topNDefault: number
  /** The np config file `topN` is read from and written to. */
  configPath: string | null
}
export const rerankerStatus = () => invoke<RerankerStatus>('reranker_status')
/** Start np's download of the ranking model if it is missing. Answers at once; the download runs on. */
export const prepareReranker = () => invoke<RerankerStatus>('prepare_reranker')

/** Settings → Models' embedding row. Every `null` is "nobody said", never "no". */
export interface EmbeddingModelStatus {
  modelId: string
  present: boolean | null
  bytesTotal: number | null
  downloading: Downloading | null
  /** `fetching` while the download Jott started runs. */
  busy: string | null
  /** The last download that failed, in note-processor's words. */
  error: string | null
  /** Embeddings are switched on for this folder. */
  enabled: boolean
  /** note-processor embeds through a server, so there is nothing to download. */
  external: boolean
}
export const embeddingModel = () => invoke<EmbeddingModelStatus>('embedding_model')
export const downloadEmbeddingModel = () => invoke<EmbeddingModelStatus>('download_embedding_model')
export const cancelModelDownload = (which: 'embedding' | 'reranker') => invoke<void>('cancel_model_download', { which })
/** Hand np a ranking model somebody downloaded themselves; np checks it against the pinned digest. */
export const installReranker = (path: string) => invoke<RerankerStatus>('install_reranker', { path })
export const setRerankTopN = (n: number) => completed(invoke<void>('set_rerank_top_n', { n }))
/** The native file picker, for the hand-downloaded model. `null` is a cancelled dialog. */
export async function pickRerankerFile(): Promise<string | null> {
  const picked = await open({
    directory: false,
    multiple: false,
    title: 'Choose the downloaded ranking model',
    filters: [{ name: 'GGUF model', extensions: ['gguf'] }],
  })
  return typeof picked === 'string' ? picked : null
}

/** The native file picker for Import as OKF. An empty list is a cancelled dialog. */
export async function pickImportFiles(): Promise<string[]> {
  const picked = await open({
    directory: false,
    multiple: true,
    title: 'Choose documents to import as OKF',
    filters: [
      { name: 'Documents', extensions: ['md', 'markdown', 'txt', 'html', 'htm', 'docx', 'pptx', 'xlsx', 'pdf'] },
      { name: 'All files', extensions: ['*'] },
    ],
  })
  if (Array.isArray(picked)) return picked
  return typeof picked === 'string' ? [picked] : []
}

/** A question with two answers, asked outside the status line. False when nobody answered. */
export const askConfirm = (message: string, title: string) => confirm(message, { title })

// ---- versions and sync (`crates/jott-core/src/history.rs`; `ipc.test.ts` pins these against it) ----

export interface InstallHint {
  url: string
  commands: string[]
}

export interface GitReport {
  found: boolean
  path: string | null
  version: string | null
  /** `configured` (chosen in Settings), `path` (the program search path) or `usual` (a standard install folder). */
  source: 'configured' | 'path' | 'usual' | null
  configured: string | null
  problem: string | null
  install: InstallHint
}

export interface LargeFile {
  rel: string
  bytes: number
}

export interface KeptBoth {
  rel: string
  remoteCopy: string
}

export type SyncOutcome =
  | { kind: 'upToDate' }
  | { kind: 'pushed'; commits: number }
  | { kind: 'pulled'; commits: number; paths: string[] }
  | { kind: 'merged'; pulled: number; pushed: number; paths: string[]; keptBoth: KeptBoth[] }

export interface SyncReport {
  atMs: number
  outcome: SyncOutcome | null
  error: string | null
}

export interface Identity {
  name: string
  email: string
}

export interface HistoryStatus {
  git: GitReport
  enabled: boolean
  existing: 'unknown' | 'nothing' | 'atRoot' | 'inside' | 'appData'
  insideTop: string | null
  layout: 'inVault' | 'appData' | null
  cloud: string | null
  identity: Identity | null
  remote: string | null
  syncOffered: boolean
  quietSecs: number
  syncOnOpenClose: boolean
  tooLarge: LargeFile[]
  lastVersionAtMs: number | null
  pending: boolean
  lastSync: SyncReport | null
  problem: string | null
}

export interface Version {
  id: string
  /** Seconds since the epoch. */
  at: number
  message: string
  /** The note's path in that version, which differs from today's after a rename. */
  rel: string
}

export const historyStatus = () => invoke<HistoryStatus>('history_status')
export const historyCheckGit = () => invoke<HistoryStatus>('history_check_git')
export const historySetGitPath = (path: string | null) => invoke<HistoryStatus>('history_set_git_path', { path })
export const historyEnable = () => invoke<HistoryStatus>('history_enable')
export const historyDisable = () => invoke<HistoryStatus>('history_disable')
export const historySetIdentity = (name: string, email: string) => invoke<HistoryStatus>('history_set_identity', { name, email })
export const historySetOptions = (quietSecs: number, syncOnOpenClose: boolean) =>
  invoke<HistoryStatus>('history_set_options', { quietSecs, syncOnOpenClose })
export const historyVersionNow = () => invoke<HistoryStatus>('history_version_now')
export const historyVersions = (rel: string) => invoke<Version[]>('history_versions', { rel })
export const historyVersionText = (id: string, rel: string) => invoke<string>('history_version_text', { id, rel })
/** Put `versionRel` as recorded in version `id` back into `rel`, as a new version. */
export const historyRestore = (rel: string, id: string, versionRel: string) =>
  invoke<WriteResult>('history_restore', { rel, id, versionRel })
export const historyConnect = (url: string) => invoke<HistoryStatus>('history_connect', { url })
export const historyDisconnect = () => invoke<HistoryStatus>('history_disconnect')
export const historySync = () => invoke<HistoryStatus>('history_sync')
// §14's two answers are not one command: *reload* re-reads the file (`readNote`), and *keep* is a
// decision the window makes locally — it changes nothing on disk until the next save.

/** Everything the diagnostics drawer shows: runtime facts, the queue, folder counts, and this run's rows. Built
    from memory, so opening it never waits on np — and never starts it. */
export const diagnostics = () => invoke<DiagnosticsSnapshot>('diagnostics')

/** Live backend activity. Subscribed from launch, not when the drawer opens: a row about the save that hung ten
    minutes ago is the reason somebody opens it. */
export const onTraceRow = (handler: (row: TraceEvent) => void) => listen<TraceEvent>('trace://row', (e) => handler(e.payload))

export const onIngestEvent = (handler: (event: IngestEvent) => void) => listen<IngestEvent>('ingest://event', (e) => handler(e.payload))
export const onVaultChanged = (handler: (change: VaultChanged) => void) => listen<VaultChanged>('vault://changed', (e) => handler(e.payload))
export const onNpMissing = (handler: (payload: NpMissingPayload) => void) => listen<NpMissingPayload>('np://missing', (e) => handler(e.payload))

/** Asked once when the window closes, so the queue can finish what it started (§11).
 *
 * Nothing here calls it: the shell runs the same close-out itself when it is told to quit
 * (`apps/shell/src/main.rs`, `RunEvent::ExitRequested`), which is where an async wait actually works. It stays on
 * the surface because the command is registered and the dev harness answers it — but a save on unload is not what
 * this is for. The helper that claimed otherwise went in issue #1's fix: Tauri does not guarantee an `invoke`
 * fired from an unload hook reaches Rust, and `Editor.svelte`'s `pagehide` handler saves through `save_note`. */
export const flushOnClose = () => invoke<void>('flush_on_close')

// ---- chat (`crates/jott-core/src/chat/service.rs`; `chat_service.rs` pins these shapes on the Rust side) ----

/** Whether the model may change notes: never, after asking each time, or without asking. */
export type WritePolicy = 'off' | 'ask' | 'allow'

export interface ChatSettings {
  baseUrl: string
  model: string
  useTools: boolean
  notesPerSearch: number
  rerankBaseUrl: string
  rerankModel: string
  /** How many times the model may call tools before it has to answer. */
  maxRounds: number
  writes: WritePolicy
}

export interface ChatStatus {
  settings: ChatSettings
  /** Whether a token is saved. The token itself never reaches the window. */
  chatTokenSaved: boolean
  rerankTokenSaved: boolean
  /** An address and a model are set. */
  ready: boolean
  /** The chat server's host and where it is, for sentences about where note text goes. */
  host?: string | null
  place?: Place | null
  rerankHost?: string | null
  rerankPlace?: Place | null
  /** The credential store could not be asked, in its own words. */
  secretError: string | null
}

export type Place = 'thisComputer' | 'network' | 'internet'

export interface HostAsk {
  host: string
  place: Place
  role: 'chat' | 'rerank'
}

export interface ChatFailure {
  kind:
    | 'notConfigured'
    | 'consentNeeded'
    | 'busy'
    | 'stopped'
    | 'failed'
    | 'noVault'
    | 'secret'
    | 'io'
    | 'badSlot'
    | 'badAddress'
    | 'unreachable'
    | 'unauthorized'
    | 'notFound'
    | 'toolsRefused'
    | 'refused'
    | 'malformed'
    | 'cut'
    | 'badWidth'
    | 'badModel'
    | 'notReady'
    | 'np'
  message: string
  /** For `consentNeeded`: the servers this folder has not allowed yet. */
  hosts?: HostAsk[]
}

export interface ChatTurn {
  text: string
  /** Notes the model read, in order, once each. */
  used: string[]
  /** Notes the model created or changed. Absent from an older core. */
  changed?: string[]
  toolsRefused: boolean
}

/** A change the model wants to make, shown to the person before anything is written. */
export interface ApprovalRequest {
  id: number
  action: 'create' | 'append' | 'edit' | 'replace'
  path: string
  /** "create ideas/garden.md" */
  summary: string
  /** The text that goes away, when any does. */
  removed: string | null
  /** The text that arrives. */
  added: string
}

/** `working`: a tool started and has not finished; the next `step` closes it. `changed`: a note was written.
 *  `approval`: a change waits for the person's answer. */
export type ChatEvent =
  | { type: 'text' | 'step' | 'notice' | 'working' | 'changed'; text: string }
  | { type: 'approval'; text: ApprovalRequest }

export type TokenSlot = 'chat' | 'rerank'

export const chatStatus = () => invoke<ChatStatus>('chat_status')
export const chatSaveSettings = (settings: ChatSettings) => invoke<ChatStatus>('chat_save_settings', { settings })
/** `null` or blank removes the saved token. */
export const chatSetToken = (slot: TokenSlot, token: string | null) => invoke<ChatStatus>('chat_set_token', { slot, token })
/** Tries a server before it is saved. `token: null` uses the saved one. Answers the chat server's model list. */
export const chatTest = (slot: TokenSlot, base: string, model: string, token: string | null) =>
  invoke<string[]>('chat_test', { slot, base, model, token })
export const chatAllow = (hosts: string[]) => completed(invoke<void>('chat_allow', { hosts }))

// ---- the embedding server (`crates/jott-core/src/embed_server.rs`, `EmbedServerView` in `ipc.rs`) ----

export interface EmbedServerSettings {
  baseUrl: string
  model: string
  /** The width of the server's vectors. np needs it, and it is part of the vectors' identity. */
  dim: number | null
  prefixDoc: string
  prefixQuery: string
}

export interface EmbedServerView {
  settings: EmbedServerSettings
  /** Whether a token is saved. The token itself never reaches the window. */
  tokenSaved: boolean
  /** An address, a model and a width are set. */
  ready: boolean
  host: string | null
  place: Place | null
  secretError: string | null
  /** np's settings name the server as where vectors come from. */
  inUse: boolean
  /** The open folder may send note text to the server's host. */
  allowedHere: boolean
  /** This np can take vectors from a server (0.10.0 or newer). */
  npSupports: boolean
}

export const embedServerStatus = () => invoke<EmbedServerView>('embed_server_status')
export const embedServerSave = (settings: EmbedServerSettings) => invoke<EmbedServerView>('embed_server_save', { settings })
/** `null` or blank removes the saved token. */
export const embedServerSetToken = (token: string | null) => invoke<EmbedServerView>('embed_server_set_token', { token })
/** Embeds the fixed word `test`; answers the width of the server's vectors. `token: null` uses the saved one. */
export const embedServerTest = (base: string, model: string, token: string | null) =>
  invoke<number>('embed_server_test', { base, model, token })
export const embedServerUse = (on: boolean) => invoke<EmbedServerView>('embed_server_use', { on })
export const embedServerAllow = () => invoke<EmbedServerView>('embed_server_allow')
/** The person's clock, so the model's `current_time` and the dates the tools print are the ones on their wall. */
export interface LocalClock {
  offsetMinutes: number
  zone: string
}

export function localClock(at: Date = new Date()): LocalClock {
  let zone = ''
  try {
    zone = Intl.DateTimeFormat().resolvedOptions().timeZone ?? ''
  } catch {
    zone = ''
  }
  // `getTimezoneOffset` counts minutes *behind* UTC; core wants minutes east of it.
  return { offsetMinutes: -at.getTimezoneOffset(), zone }
}

export const chatSend = (question: string, mode: SearchMode) =>
  invoke<ChatTurn>('chat_send', { question, mode, clock: localClock() })
export const chatStop = () => invoke<boolean>('chat_stop')
export const chatReset = () => completed(invoke<void>('chat_reset'))
/** The panel opened: np may load its models now rather than during the first question. Answers at once. */
export const chatWarm = () => completed(invoke<void>('chat_warm'))
export const onChatEvent = (handler: (event: ChatEvent) => void) =>
  listen<ChatEvent>('chat://event', (envelope) => handler(envelope.payload))
/** The person's answer to a change the model wants to make. `all` allows every further change in this chat. */
export const chatApprove = (id: number, allow: boolean, all = false) => invoke<boolean>('chat_approve', { id, allow, all })

// ---- one token for every endpoint, or one each (`crates/jott-core/src/llm/tokens.rs`) ----

export interface TokensStatus {
  /** One token is used for every endpoint. */
  shared: boolean
  sharedSaved: boolean
  secretError: string | null
}

export const tokensStatus = () => invoke<TokensStatus>('tokens_status')
export const tokensSetShared = (on: boolean) => invoke<TokensStatus>('tokens_set_shared', { on })
/** `null` or blank removes the shared token. */
export const tokensSetSharedToken = (token: string | null) => invoke<TokensStatus>('tokens_set_shared_token', { token })

// ---- converting a note to the Open Knowledge Format (`crates/jott-core/src/chat/okf.rs`) ----

export interface OkfDraft {
  text: string
  model: string
  /** The server stopped the answer because it ran out of room, so the end of the note may be missing. */
  cut: boolean
  /** What core's OKF check found: errors block accepting the draft until they are fixed. */
  check: { errors: string[]; warnings: string[] }
  /** Target bundle folder (for example `"knowledge"`). */
  suggestedBundle?: string
  /** Suggested path inside `suggestedBundle` (for example `"meetings/call-with-anna.md"`). */
  suggestedPath?: string
  /** True when `suggestedPath` matches an existing concept in `suggestedBundle` other than the source note. */
  mergesExisting?: boolean
}

/** Sends the note's text to the chat model and answers the converted document. Nothing is written. `files` is every
 *  file in the folder, so the note's `[[wikilinks]]` can be resolved. */
export const okfConvert = (rel: string, text: string, files: string[], bundle: string | null = null) =>
  invoke<OkfDraft>('okf_convert', { rel, text, files, bundle })
export const okfCancel = () => invoke<boolean>('okf_cancel')
/** The person accepted the reviewed draft: answers it with their `verified` event added. Refuses a draft that is not
 *  valid OKF. Nothing is written. */
export const okfVerify = (text: string, reviewer: string) => invoke<string>('okf_verify', { text, reviewer })

// ---- the editor's rendered view and the OKF fields of the note on screen (`render.rs`, `chat/okf_fields.rs`) ----

/** The note as HTML that core has already sanitised: every top-level block carries `data-line`, task boxes are
 *  `span.task-box[data-line]`, wikilinks are `a[data-wikilink]`, and images are links (`a.image`). */
export interface Rendered {
  html: string
}

export const renderMarkdown = (text: string) => invoke<Rendered>('render_markdown', { text })

export interface OkfEvent {
  by: string
  at: string
}

export interface OkfVerifiedEvent extends OkfEvent {
  current: boolean
}

export type TrustTier = 'unverified' | 'machine-confirmed' | 'human-reviewed'

export interface OkfSourceRef {
  id: string | null
  title: string | null
  resource: string
}

/** The frontmatter read as an OKF consumer reads it. `concept` is false for a plain note, which shows no panel. */
export interface OkfFields {
  frontmatter: boolean
  concept: boolean
  type: string | null
  title: string | null
  description: string | null
  tags: string[]
  status: string | null
  resource: string | null
  staleAfter: string | null
  sources: OkfSourceRef[]
  generated: OkfEvent | null
  verified: OkfVerifiedEvent[]
  tier: TrustTier
  reviewedBeforeChange: boolean
  stale: boolean
  /** Keys the panel does not edit; they are kept as written. */
  otherKeys: string[]
  check: { errors: string[]; warnings: string[] }
}

/** One change from the panel: `null` removes the key. */
export interface FieldEdit {
  key: 'type' | 'title' | 'description' | 'tags' | 'status' | 'resource' | 'stale_after'
  value: string | string[] | null
}

export const okfFields = (text: string) => invoke<OkfFields>('okf_fields', { text })
/** Each answers the note's new text and writes nothing: the editor takes it like typing and saves it as usual. */
export const okfSetFields = (text: string, edits: FieldEdit[]) => invoke<string>('okf_set_fields', { text, edits })
export const okfMakeConcept = (
  text: string,
  edits: FieldEdit[],
  author: string | null,
  rel: string | null = null,
  files: string[] = [],
  verified = false,
) => invoke<string>('okf_make_concept', { text, edits, author, rel, files, verified })
export const okfStampGenerated = (text: string, author: string) => invoke<string>('okf_stamp_generated', { text, author })

/** The text to save when the person accepts a converted note: their review is recorded only when `reviewer` is given,
 *  and the original's line endings are kept. Refuses a draft that is not valid OKF. Nothing is written. */
export const okfAccept = (text: string, original: string, reviewer: string | null) =>
  invoke<string>('okf_accept', { text, original, reviewer })

export interface OkfConverted {
  text: string
  converted: number
  /** Wikilinks left as they were because more than one file has that name. */
  ambiguous: { link: string; files: string[] }[]
}

/** The note with its `[[wikilinks]]` written as standard Markdown links. Nothing is written. */
export const okfConvertWikilinks = (text: string, rel: string, files: string[]) =>
  invoke<OkfConverted>('okf_convert_wikilinks', { text, rel, files })

export interface OkfSuggestion {
  type: string
  title: string
  description: string
  tags: string[]
}

/** Sends the note to the chat model for its type, title, description and tags. The window asks first. */
export const okfSuggestFields = (rel: string, text: string) => invoke<OkfSuggestion>('okf_suggest_fields', { rel, text })

// ---- OKF bundles and Import as OKF (`crates/jott-core/src/okf/`) ----

export interface OkfBundle {
  /** Vault-relative folder; its `index.md` has `okf_version`. */
  rel: string
  okfVersion: string | null
  title: string | null
  description: string | null
  license: string | null
}

export interface OkfNewBundle {
  folder: string
  title: string
  description: string
  license: string | null
}

export interface OkfFinding {
  /** Vault-relative. */
  path: string
  /** 0 when the finding is about the bundle, not a line. */
  line: number
  level: 'error' | 'warning' | 'info'
  code: string
  message: string
}

export interface OkfReport {
  bundle: string
  okfVersion: string | null
  concepts: number
  filesChecked: number
  errors: number
  warnings: number
  info: number
  findings: OkfFinding[]
}

export const okfBundles = () => invoke<OkfBundle[]>('okf_bundles')
export const okfBundleInit = (bundle: OkfNewBundle) => invoke<OkfBundle>('okf_bundle_init', { bundle })
export const okfBundleCheck = (bundle: string) => invoke<OkfReport>('okf_bundle_check', { bundle })
/** Regenerates the bundle's index files Jott wrote; hand-written ones are kept. Answers the files written. */
export const okfBundleRefresh = (bundle: string) => invoke<string[]>('okf_bundle_refresh', { bundle })

export interface OkfSource {
  sourceId: string
  kind: string
  origin: string
  fileName: string
  title: string | null
  author: string | null
  modified: string | null
  markdown: string
  sha256: string
  warnings: string[]
}

export interface OkfRead {
  input: string
  source: OkfSource | null
  error: string | null
}

export interface OkfProposedConcept {
  /** Inside the bundle, with `.md`. */
  path: string
  title: string
  sourceIds: string[]
  text: string
  check: { errors: string[]; warnings: string[] }
  grounding: string[]
  exists: boolean
}

export interface OkfProposal {
  model: string
  concepts: OkfProposedConcept[]
  problems: string[]
  warnings: string[]
}

export interface OkfWritten {
  concepts: string[]
  originals: string[]
  indexes: string[]
}

/** Reads files and URLs on this machine. Nothing is sent to a model. */
export const okfImportRead = (paths: string[], urls: string[]) => invoke<OkfRead[]>('okf_import_read', { paths, urls })
/** Sends the documents to the chat model for proposed concepts. The window asks first. Nothing is written. */
export const okfImportPropose = (bundle: string, sources: OkfSource[]) =>
  invoke<OkfProposal>('okf_import_propose', { request: { bundle, sources } })
/** Writes the accepted concepts as new files, copies local originals in, and updates log.md and the indexes. */
export const okfImportWrite = (bundle: string, concepts: { path: string; text: string }[], sources: OkfSource[]) =>
  invoke<OkfWritten>('okf_import_write', { accepted: { bundle, concepts, sources } })

export interface OkfExistingConcept {
  path: string
  type: string
  title: string
  description: string
}

export interface OkfFileIntoBundleRequest {
  sourceRel: string
  original: string
  bundle: string
  conceptPath: string
  draftRel?: string | null
  text: string
  reviewer?: string | null
  allowOverwrite?: boolean
  archiveOriginal?: boolean
}

export interface OkfFiledOutcome {
  conceptRel: string
  bundle: string
  archivedTo: string | null
  merged: boolean
  relinked: string[]
  ambiguousLinks: LinkRewrite[]
  indexes: string[]
}

export interface OkfLooseNote {
  rel: string
  title: string
  words: number
  isConcept: boolean
  isTodayDaily: boolean
}

export interface OkfClusteredConcept {
  path: string
  title: string
  sourceRels: string[]
  text: string
  check: { errors: string[]; warnings: string[] }
  grounding: string[]
  mergesExisting: boolean
}

export interface OkfClusterProposal {
  bundle: string
  model: string
  concepts: OkfClusteredConcept[]
  problems: string[]
  warnings: string[]
}

export interface OkfClusterWritten {
  bundle: string
  concepts: string[]
  archived: string[]
  relinked: string[]
  ambiguousLinks: LinkRewrite[]
  indexes: string[]
}

export const okfBundleConcepts = (bundle: string) =>
  invoke<OkfExistingConcept[]>('okf_bundle_concepts', { bundle })

export const okfFileIntoBundle = (request: OkfFileIntoBundleRequest) =>
  invoke<OkfFiledOutcome>('okf_file_into_bundle', { request })

export const okfLooseNotes = () => invoke<OkfLooseNote[]>('okf_loose_notes')

export const okfClusterPropose = (bundle: string, rels: string[]) =>
  invoke<OkfClusterProposal>('okf_cluster_propose', { request: { bundle, rels } })

export const okfClusterWrite = (
  bundle: string,
  concepts: { path: string; text: string; sourceRels: string[]; allowOverwrite: boolean }[],
  archiveOriginals: boolean,
  reviewer: string | null = null,
) => invoke<OkfClusterWritten>('okf_cluster_write', { accepted: { bundle, concepts, archiveOriginals, reviewer } })

// ---- Links, safe rename/move relinking, vault images, tags, and Reveal in Explorer ----

export interface Backlink {
  src: string
  line: number
  kind: string
  target: string
  snippet: string
}

export interface OutgoingLink {
  dst: string | null
  line: number
  kind: string
  target: string
}

export interface UnresolvedLink {
  src: string
  line: number
  kind: string
  target: string
  snippet: string
}

export interface NoteLinksView {
  indexed: boolean
  incoming: Backlink[]
  outgoing: OutgoingLink[]
  unresolved: UnresolvedLink[]
}

export interface LinkRewrite {
  id: string
  src: string
  line: number
  colStart: number
  colEnd: number
  before: string
  after: string
  ambiguous: boolean
  snippet: string
}

export interface RelinkPlan {
  from: string
  to: string
  edits: LinkRewrite[]
}

export interface SavedImage {
  rel: string
  alt: string
  deduplicated: boolean
}

export interface VaultImage {
  rel: string
  mime: string
  base64: string
  size: number
}

export interface ImageCatalogEntry {
  rel: string
  name: string
  size: number
  mtimeMs: number | null
  altTexts: string[]
  linkedNotes: string[]
}

export interface TagEntry {
  tag: string
  count: number
  notes: string[]
}

export interface VaultIndexExtras {
  images: ImageCatalogEntry[]
  tags: TagEntry[]
}

export const listLinks = (rel: string | null = null) => invoke<NoteLinksView>('list_links', { rel })
export const previewRelink = (from: string, to: string) => invoke<RelinkPlan>('preview_relink', { from, to })
export const applyRelink = (edits: LinkRewrite[]) => invoke<string[]>('apply_relink', { edits })
export const saveImageAsset = (name: string, base64: string) => invoke<SavedImage>('save_image_asset', { name, base64 })
export const readVaultImage = (rel: string) => invoke<VaultImage>('read_vault_image', { rel })
export const vaultIndexExtras = () => invoke<VaultIndexExtras>('vault_index_extras')
export const resolveEntryPath = (rel: string | null = null) => invoke<string>('resolve_entry_path', { rel })

