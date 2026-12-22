<script lang="ts">
  // The window: a slim sidebar with the tree, the note filling the rest, and everything else out of the way until it
  // is asked for — the palette (Ctrl+P), a prompt, the status popover, a toast in the corner.
  // Everything factual here came from a command or an event; the decisions live in the tested modules
  // (`tree.ts`, `saveState.ts`, `statusLine.ts`) and in `jott-core`.

  import { onDestroy, onMount, tick } from 'svelte'
  import Settings from './lib/Settings.svelte'
  import VersionsPanel from './lib/VersionsPanel.svelte'
  import { canRestore, type HistoryAction } from './lib/history'
  import Diagnostics from './lib/Diagnostics.svelte'
  import Editor from './lib/Editor.svelte'
  import Sidebar from './lib/Sidebar.svelte'
  import TopBar from './lib/TopBar.svelte'
  import Palette from './lib/Palette.svelte'
  import Prompt, { type Dialog } from './lib/Prompt.svelte'
  import StatusPopover from './lib/StatusPopover.svelte'
  import Toast from './lib/Toast.svelte'
  import EmptyState from './lib/EmptyState.svelte'
  import { commandList, type CommandId } from './lib/palette'
  import { loadRecent, pushRecent, renameRecent, saveRecent, whenChanged } from './lib/recent'
  import { saveWord, statusItem, needFor, type Need } from './lib/statusItem'
  import {
  actionsFor,
  countArchivedOriginals,
  filterArchivedOriginals,
  flattenTree,
  isArchivedOriginalPath,
  moveTargets,
  moveTo,
  notesAwaitingEmbedding,
  notesAwaitingIndex,
  notesEmbedded,
  planMoveInto,
  sortTreeNodes,
  targetFolder,
  toolbarTarget,
} from './lib/tree'
  import type { TreeAction, TreeSort } from './lib/tree'
  import { bareKeyFor, escapeAction, isTypingTarget, shortcutFor } from './lib/shortcuts'
  import ChatPanel from './lib/ChatPanel.svelte'
  import Today from './lib/Today.svelte'
  import PinnedPane from './lib/PinnedPane.svelte'
  import RelinkDialog from './lib/RelinkDialog.svelte'
  import OkfDialog from './lib/OkfDialog.svelte'
  import OkfBundleDialog from './lib/OkfBundleDialog.svelte'
  import OkfClusterDialog from './lib/OkfClusterDialog.svelte'
  import OkfImportDialog from './lib/OkfImportDialog.svelte'
  import { copyPath, REVIEWER_KEY } from './lib/okf'
  import { clearVaultImageCache, invalidateVaultImage, isRasterImageName } from './lib/vaultImages'
  import {
    canGoBack,
    canGoForward,
    EMPTY_NAV,
    pushNav,
    removeFromNav,
    renameInNav,
    stepNav,
    type NavStack,
    type OutlineHeading,
  } from './lib/navHistory'
  import { EDITOR_DEFAULTS, loadEditorSettings, saveEditorSettings, toggleReading, type EditorSettings, type ViewMode } from './lib/editorMode'
  import { CHAT_DEFAULT, CHAT_WIDTH_KEY, clampChatWidth } from './lib/chat'
  import { searchIsCurrent } from './lib/searchState'
  import { modelReadySentence, statusFor, type Status } from './lib/statusLine'
  import { cardOffersServer, cardSentences, serverOffer } from './lib/consentHelp'
  import { createBlocked } from './lib/createHere'
  import { formatsSentence, opensAsText, planNoteName, suggestNoteName } from './lib/noteName'
  import { localDay } from './lib/today'
  import { rerankDownload } from './lib/rerankStatus'
  import type { ConsentOutcome } from './lib/ipc'
  import type { ModelFacts } from './lib/modelStatus'
  import { downloading as modelsMoving, MODELS_INTRO_KEY, needsSwitchingOn, showModelsIntro } from './lib/models'
  import { serverConsentSentence } from './lib/embedServer'
  import { downloadSentence, initialWatch, readMarker, type WatchState } from './lib/downloadWatch'
  import { openUrl, revealItemInDir } from '@tauri-apps/plugin-opener'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { isPermissionGranted, requestPermission, sendNotification } from '@tauri-apps/plugin-notification'
  import { notifyBody, shouldNotify, type Permission } from './lib/notify'
  import type { SavePhase } from './lib/saveState'
  import * as ipc from './lib/ipc'
  import { loadSettings, saveMode, savePrefix, saveRerank, type SearchMode } from './lib/searchSettings'
  import {
    SIDE_DEFAULT,
    SIDE_MIN,
    clampSide,
    loadLayout,
    saveSide,
    sideFromPointer,
    sideMax,
  } from './lib/layoutSize'
  import type { DiagnosticsSnapshot, TraceEvent } from './lib/diagnostics'
  import type { AboutInfo, ConsentHelp, FetchedRecord, IngestEvent, NoteContent, RegistryInfo, SearchResults, VaultListing } from './lib/ipc'

  let registry = $state<RegistryInfo | null>(null)
  let listing = $state<VaultListing | null>(null)
  /** Open folders, for this run of the app (§9). A `Set` that gets replaced rather than mutated. */
  let openFolders = $state<Set<string>>(new Set())
  let selected = $state<string | null>(null)
/** The folder the toolbar will make its next note or folder inside, as the tree spells it (no trailing slash). */
  let selectedFolder = $state<string | null>(null)
  let note = $state<NoteContent | null>(null)
  /** Bumped to put text into the editor from outside: a silent reload, or an accepted mirror (§14). */
  let external = $state<{ text: string; token: number } | null>(null)
  let externalToken = 0
  /** "Keep typing" was pressed for this note, so its conflict banner stands down. */
  let keptRel = $state<string | null>(null)
  /** The editor's own phase, reported rather than guessed at here (§14). */
  let editorPhase = $state<SavePhase>('clean')

  let status = $state<Status | null>(null)
  let consent = $state<Extract<IngestEvent, { needsConsent: unknown }>['needsConsent'] | null>(null)
  /** np embeds with a server and this folder has not been allowed to send it note text. Asked once per session. */
  let serverAsk = $state<Extract<IngestEvent, { needsServerConsent: unknown }>['needsServerConsent'] | null>(null)
  let serverAllowing = $state(false)
  /** The embedding server from Settings → Endpoints, as core reports it for the open folder. `null` until asked. */
  let embedServer = $state<ipc.EmbedServerView | null>(null)

  async function readEmbedServer() {
    const vault = listing?.vault ?? null
    try {
      const view = await ipc.embedServerStatus()
      if ((listing?.vault ?? null) === vault) embedServer = view
    } catch {
      // A core without the command, or no answer: the card falls back to the download sentence.
    }
  }

  /** The endpoints changed in Settings, or the server was switched on from a card: everything that read them reads
   *  again, and a download question the server has answered goes away. */
  async function afterEndpointsChanged() {
    await readEmbedServer()
    if (embedServer?.inUse) {
      consent = null
      if (embedServer.allowedHere) serverAsk = null
    }
    void readConsentHelp()
    modelAskedFor = null
    void askModel()
  }

  /** The card's and the popover's "Use it for this folder": switch note-processor to the server and allow this
   *  folder's notes to go to it, in one press, after a sentence that named the host. */
  async function useServerHere() {
    serverAllowing = true
    try {
      if (!embedServer?.inUse && !(await call(() => ipc.embedServerUse(true)))) return
      if (await call(() => ipc.embedServerAllow())) serverAsk = null
      await afterEndpointsChanged()
    } finally {
      serverAllowing = false
    }
  }

  async function allowServer() {
    serverAllowing = true
    try {
      if (await call(() => ipc.embedServerAllow())) serverAsk = null
    } finally {
      serverAllowing = false
    }
    void readEmbedServer()
  }
  let npMissing = $state<ipc.NpMissingPayload | null>(null)
  /** One line of what went wrong, in the command's own words (§4). */
  let problem = $state<string | null>(null)
  /** And one line of what just happened, for actions with no other visible effect. */
  let notice = $state<string | null>(null)
  /** The About panel: both versions and which np file this run picked. Fetched on first open, not at
      startup — it may ask np a question, and the window should not wait on that to paint (§13). */
  let about = $state<AboutInfo | null>(null)
  /** Notes that have never been indexed. Opening a folder runs no pass — indexing writes into the vault
      (`INDEX.md`), so it stays something you ask for once, not something that happens to a folder you were
      only looking at (§11). This is what makes "I opened it and nothing happened" sayable. */
  let awaitingIndex = $derived(listing ? notesAwaitingIndex(listing.nodes) : 0)
  /** Indexed but never embedded: search finds these notes' words and not their meanings. */
  let awaitingEmbed = $derived(listing ? notesAwaitingEmbedding(listing.nodes) : 0)
/** Notes against everything else in this folder. note-processor parses only `.md`, so a vault of `notes.txt` and
    `scan.pdf` is a folder whose files Jott can list but cannot search — said once, from the rows already walked. */
  // A destination is a promise about where the next file goes, so it is only true while the walk still shows the folder
  // it names. Trash or rename that folder and core would happily re-create it on the next **+ note** — it makes parents
  // — so the tooltip would be promising to undo what was just done.
  let destination = $derived(
    toolbarTarget(
      selectedFolder !== null &&
        listing?.nodes.some((n) => n.kind === 'Folder' && (n.rel === selectedFolder || `${n.rel}/` === selectedFolder))
          ? selectedFolder
          : null,
    ),
  )
  let formatsNotice = $derived(
    listing
      ? formatsSentence({
          notes: listing.nodes.filter((n) => n.kind === 'Note').length,
          others: listing.nodes.filter((n) => n.kind === 'Attachment' || n.kind === 'Image').length,
        })
      : null,
  )
  /** What np would need to set embeddings up — its model, its folder, the size when anybody measured one.
      `null` means either "nothing to offer" or "not asked yet for this vault", and `offerAskedFor` says which. */
  let embeddingsOffer = $state<ipc.ConsentOffer | null>(null)
  let offerAskedFor: string | null = null
  /** What np said about the model behind this folder: configured, on disk, in use here. `null` means nobody has been
      asked yet for this folder, which draws no dot at all — an absence on screen rather than a grey one that reads as
      "switched off". */
  let modelStatus = $state<ipc.ModelStatus | null>(null)
  let modelAskedFor: string | null = null
  /** The download banner's two pieces of state. `downloadShown` is what is on screen *now*; `downloadWatch` is what
      the last poll saw, so the next reading can be compared with it. Both live in `lib/downloadWatch.ts`'s rule
      rather than in markup, because "is this marker live?" is a question with a testable answer. */
  let downloadShown = $state<ipc.Downloading | null>(null)
  let downloadWatch: WatchState = initialWatch

  /** The dot's facts: np's answers about the model, plus how many notes in *this* folder carry vectors. Both halves are
      needed — "the weights are on my disk" and "this folder can be searched by meaning" are different sentences, and
      only the second explains an empty semantic search. Each key is named rather than spread: a proxied `$state` object
      hands back `undefined` for a key nobody set, and `undefined` must not reach a dot that reads `null` as "off". */
  const modelFacts = $derived<ModelFacts | null>(
    // `listing === null` means no folder is open — which is not a folder whose np is quiet. Answering from the old
    // status here would keep describing a vault that has been closed or trashed.
    modelStatus === null || listing === null
      ? null
      : {
          provider: modelStatus.provider ?? null,
          modelId: modelStatus.modelId ?? null,
          present: modelStatus.present ?? null,
          bytesTotal: modelStatus.bytesTotal ?? null,
          configUnreadable: modelStatus.configUnreadable ?? false,
          modelsDirError: modelStatus.modelsDirError ?? null,
          embeddedNotes: listing ? notesEmbedded(listing.nodes) : 0,
        },
  )
  /** What np's settings actually say, read after a pass that could not embed. `null` means "not asked yet". */
  let consentHelp = $state<ConsentHelp | null>(null)
  /** The last sentence np sent as a refusal, kept word for word for the card to quote (§4). */
  let lastRefusal = $state<string | null>(null)
  /** What note-processor answered to the button this window pressed (0.5.x). It outranks the file's state in the card,
   *  because "np wrote these two settings ten seconds ago" is a truer sentence than a re-read of the file — and it is
   *  the only version that can admit a refusal. */
  let consentOutcome = $state<ConsentOutcome | null>(null)
  /** A model that this run's embed pass downloaded. The announcement outlives the status line and goes when the
      next pass supersedes it or the person moves on to another note. */
  let modelReady = $state<FetchedRecord | null>(null)
  /** Somebody answered "don't notify". Held for the run: a refusal is not a question to repeat. */
  let notifyRefused = $state(false)
  let aboutLoading = $state(false)

  /** The diagnostics drawer. Its rows accumulate from launch rather than from the moment it opens: the question
      that makes somebody press Ctrl+Shift+D is always about something that already happened. */
  let showDiagnostics = $state(false)
  let snapshot = $state<DiagnosticsSnapshot | null>(null)
  let traceRows = $state<TraceEvent[]>([])

  let searchQuery = $state('')
  /** The two remembered search choices, read once at startup: which engine answers, and whether word beginnings
   * count (note-processor#6). Both change what a query *means*, so each is decided once and expected to stay; both
   * default to note-processor's own defaults rather than to an opinion of ours. */
  const storedSettings = loadSettings(typeof localStorage === 'undefined' ? null : localStorage)
  let prefixOn = $state(storedSettings.prefix)

  /** How wide the tree column is — the person's decision now, not the stylesheet's. The floors and the ceiling live in
   *  `layoutSize.ts` with the measurements behind them; what lives here is the drag, the keyboard, and the memory.
   *
   *  The handle answers the arrow keys and nothing else does. A window-level arrow listener would move the columns
   *  every time somebody read through a sentence with the caret, which is a worse bug than an unfound handle — and
   *  the handle is made findable instead: it is focusable, tinted on hover and focus, and outlined in forced colours. */
  const layoutStore = typeof localStorage === 'undefined' ? null : localStorage
  let sidePx = $state(loadLayout(layoutStore, innerWidth, innerHeight).sidePx)
  /** The viewport, mirrored into state. `innerWidth` is not reactive, so a handle that reads it directly keeps
   *  announcing the ceiling of the window somebody *had* — after a narrow-drag, a screen reader is still told about
   *  540 px this window cannot give it. The resize handler below is the only writer. */
  let viewport = $state({ w: innerWidth, h: innerHeight })
  /** True between `pointerdown` and `pointerup`, so the cursor and text selection behave while the pointer wanders.
   *  It is also what makes a released drag stop: a move that arrives without it changes nothing. */
  let draggingSide = $state(false)

  function nudgeSide(event: KeyboardEvent) {
    const step = event.shiftKey ? 48 : 16
    let next: number
    switch (event.key) {
      case 'ArrowLeft':
        next = sidePx - step
        break
      case 'ArrowRight':
        next = sidePx + step
        break
      case 'Home':
        // "Back to what it was before I moved it" has to be one key, because the first thing a person does after
        // discovering a handle is discover what they broke.
        next = SIDE_DEFAULT
        break
      default:
        return
    }
    // Arrows would otherwise scroll the tree, and Home would send it to the top of the list.
    event.preventDefault()
    sidePx = clampSide(next, viewport.w)
    // Saved at every stop: a person who nudges twice and closes the window should not lose it.
    saveSide(layoutStore, sidePx)
  }

  function startSideDrag(event: PointerEvent) {
    // The primary button only. `pointerdown` fires for every button, and taking a right-press as a grab both resized
    // the column and hijacked the gesture whose whole meaning is "leave this alone".
    if (event.button !== 0) return
    // Capture so the pointer keeps reporting to the handle while it travels over the note pane. jsdom has no capture
    // at all and some webviews refuse it for a synthetic pointer, hence both guards: a drag that cannot capture still
    // drags, it just stops tracking when the pointer leaves the strip.
    try {
      ;(event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId)
    } catch {
      // Nothing to do.
    }
    draggingSide = true
    sidePx = sideFromPointer(event.clientX, viewport.w)
  }

  function moveSideDrag(event: PointerEvent) {
    if (!draggingSide) return
    // A move that reports no button held means the release was never seen — capture refused, or the button came up
    // over the note pane. Finish here rather than latch into a handle that resizes on plain hover and leaves the
    // whole window in `user-select: none`.
    if (event.buttons === 0) {
      endSideDrag()
      return
    }
    sidePx = sideFromPointer(event.clientX, viewport.w)
  }

  /** Release, and the cancelled release too — a drag interrupted by a context menu or a lost window must not leave the
   *  cursor stuck in resize mode. Nothing is written mid-drag: a drag in progress is not yet a decision. */
  function endSideDrag() {
    if (!draggingSide) return
    draggingSide = false
    saveSide(layoutStore, sidePx)
  }

  function resetSide() {
    sidePx = SIDE_DEFAULT
    saveSide(layoutStore, sidePx)
  }

  /** A narrower window narrows the column *for now* and leaves the memory alone: the remembered width belongs to the
   *  desk this app is used on, the clamp belongs to the window it happens to be in. Rewriting the preference here is
   *  how a laptop would quietly forget the width chosen on the monitor it was docked to. */
  const onWindowResize = () => {
    viewport = { w: innerWidth, h: innerHeight }
    sidePx = clampSide(sidePx, viewport.w)
  }
  if (typeof addEventListener === 'function') addEventListener('resize', onWindowResize)
  onDestroy(() => {
    if (typeof removeEventListener === 'function') removeEventListener('resize', onWindowResize)
  })
  let searchMode = $state<SearchMode>(storedSettings.mode)
  /** The settings panel: the tester's "a settings menu to show this, so it isn't hidden". */
  let showSettings = $state(false)
  /** Versions and sync for the open folder, as core last answered; `null` until asked or with no folder open. */
  let historyState = $state<ipc.HistoryStatus | null>(null)
  /** A git call is running. One at a time: a second press would queue a second commit or push behind the first. */
  let historyBusy = $state(false)
  let historyError = $state<string | null>(null)
  /** The versions panel for the open note. */
  let showVersions = $state(false)
  let versionList = $state<ipc.Version[] | null>(null)
  /** What the note says on disk when the panel opened — what a restore would replace. */
  let versionsCurrent = $state('')
  let versionsError = $state<string | null>(null)
  let restoring = $state(false)
  const HISTORY_HINT_KEY = 'jott.historyHint'
  /** The one-time "Jott can keep versions" line. Seen once — dismissed, followed, or the panel opened — and it is gone. */
  let historyHintSeen = $state(typeof localStorage !== 'undefined' && localStorage.getItem(HISTORY_HINT_KEY) === 'seen')
  const historyHintShown = $derived(!historyHintSeen && !showSettings && historyState !== null && !historyState.enabled)
  function dismissHistoryHint() {
    historyHintSeen = true
    try {
      localStorage.setItem(HISTORY_HINT_KEY, 'seen')
    } catch {
      // No storage: the hint goes for this run and may come back once next time.
    }
  }
  /** While an answer to the embeddings question is in flight, both of its buttons are down. Two presses, two
   *  `embeddings.enable` calls, and np answers them in whichever order it likes. */
  let consentBusy = $state(false)
  /** True while np's settings are being read for the panel. */
  let embeddingsLoading = $state(false)
  /** One search with word beginnings matched, asked for from an empty answer. Deliberately not the remembered
   *  preference: pressing "try this" once should not silently decide every future search. */
  let prefixOnce = $state(false)
  /** Which folder the open buffer belongs to, captured when the note is opened. Core stores unsaved buffers per
   *  folder, and a teardown flush can arrive after the window has moved on to another one — filing A's text under
   *  B's name would give B an "unsaved changes" notice about words never typed into it. So a write that no longer
   *  matches the folder on screen is dropped rather than guessed about. */
  let bufferVault = $state<string | null>(null)
  /** The query that produced the hit this note was opened from. Kept apart from `searchQuery` on purpose: the
   * box keeps being typed in, and marks should follow the hit that was clicked, not every keystroke after it. */
  let hitQuery = $state('')
  let results = $state<SearchResults | null>(null)
  let searching = $state(false)
  /** Whether a second step reorders the top results with np's ranking model. Remembered per app, on by default. */
  let rerankOn = $state(storedSettings.rerank)
  /** True while that second step is running for the answer on screen. */
  let reranking = $state(false)
  /** The ranking model's standing for the open folder: supported, on disk, downloading, failed — and how to get it by
   *  hand. `null` until asked. */
  let reranker = $state<ipc.RerankerStatus | null>(null)
  /** The embedding model as Settings → Models shows it. Read when the folder opens and while a download runs. */
  let embedding = $state<ipc.EmbeddingModelStatus | null>(null)
  /** The finished download already asked np to switch embeddings on; asked once per folder, not once per poll. */
  let switchingOnFor: string | null = null
  let modelsIntroSeen = $state(typeof localStorage !== 'undefined' && localStorage.getItem(MODELS_INTRO_KEY) === '1')
  const modelsIntroShown = $derived(listing !== null && showModelsIntro(modelsIntroSeen, embedding))
  const rerankDownloadShown = $derived(rerankDownload(reranker))
  let rerankerAskedFor: string | null = null
  let rerankerInstalling = $state(false)
  let searchTimer: ReturnType<typeof setTimeout> | undefined

  /** The question on screen, if any: new note, new folder, rename, move (`Prompt.svelte`). */
  let dialog = $state<Dialog | null>(null)
  /** A refusal about the dialog itself, shown inside it: "that name walks out of the folder" is not a backend
   *  failure and must not look like one — and it is useless if the dialog has already closed. */
  let dialogSaid = $state<string | null>(null)
  let confirmDelete = $state<string | null>(null)
  /** The row menu: where it was opened, and for what. `null` means empty ground — only creating is on offer there. */
  let menu = $state<{ rel: string | null; x: number; y: number } | null>(null)
  /** Bumped to ask the editor to write its buffer now (Ctrl+S with focus outside it). */
  let saveSignal = $state(0)
  /** The palette (Ctrl+P): search and commands in one box. */
  let paletteOpen = $state(false)
  /** The status popover at the foot of the sidebar, the folder menu above the tree, and the note's ⋯ menu. */
  let statusOpen = $state(false)
  let vaultMenuOpen = $state(false)
  let noteMenuOpen = $state(false)
  let okfMenuOpen = $state(false)
  let outlineMenuOpen = $state(false)
  /** The OKF bundle, Cluster, and Import as OKF dialogs. */
  let okfBundleOpen = $state(false)
  let okfClusterOpen = $state(false)
  let okfImportOpen = $state(false)
  let showArchivedOriginals = $state(false)
  /** In-note Ctrl+F search bar, Editor ref, Today view, Back/Forward stack, Outline, Links, Relink, and Pinned pane. */
  let findOpen = $state(false)
  let editorRef = $state<Editor | undefined>()
  let showToday = $state(false)
  let todaySignal = $state(0)
  let navStack = $state<NavStack>(EMPTY_NAV)
  let noteHeadings = $state<OutlineHeading[]>([])
  let noteLinks = $state<ipc.NoteLinksView | null>(null)
  let vaultExtras = $state<ipc.VaultIndexExtras>({ images: [], tags: [] })
  let imageSummary = $state<string | null>(null)
  let pinnedRef = $state<{ rel: string; kind: 'Note' | 'Image'; linkedNotes: string[] } | null>(null)
  let relinkPlan = $state<ipc.RelinkPlan | null>(null)
  let relinkBusy = $state(false)
  const SORT_KEY = 'jott.treeSort'
  let treeSort = $state<TreeSort>(
    typeof localStorage !== 'undefined' && localStorage.getItem(SORT_KEY) === 'modified' ? 'modified' : 'name',
  )
  function setTreeSort(next: TreeSort) {
    treeSort = next
    try {
      localStorage.setItem(SORT_KEY, next)
    } catch {
      // No storage: lasts this run.
    }
  }
  /** Which section Settings shows first; `about` when it was opened as About. */
  let settingsSection = $state<string | null>(null)
  const SIDEBAR_KEY = 'jott.sidebarHidden'
  let sidebarHidden = $state(typeof localStorage !== 'undefined' && localStorage.getItem(SIDEBAR_KEY) === '1')
  function toggleSidebar() {
    sidebarHidden = !sidebarHidden
    try {
      localStorage.setItem(SIDEBAR_KEY, sidebarHidden ? '1' : '0')
    } catch {
      // No storage: the choice lasts this run.
    }
  }
  /** How notes are shown (Source, Styled, Live preview, Split, Reading), the toolbar, and the split's share. */
  const editorStore = typeof localStorage === 'undefined' ? null : localStorage
  const storedEditor = loadEditorSettings(editorStore)
  let editorSettings = $state<EditorSettings>(storedEditor)
  /** The editing mode Ctrl+Shift+E returns to from the reading view. */
  let lastEditing: ViewMode = storedEditor.mode === 'reading' ? EDITOR_DEFAULTS.mode : storedEditor.mode
  function setEditorSettings(next: Partial<EditorSettings>) {
    editorSettings = { ...editorSettings, ...next }
    if (editorSettings.mode !== 'reading') lastEditing = editorSettings.mode
    saveEditorSettings(editorStore, editorSettings)
  }
  /** "Make OKF concept…" was chosen for the open note. */
  let makingOkf = $state(false)
  $effect(() => {
    void selected
    makingOkf = false
  })
  /** The person's name in OKF (`human:<name>`), shared with the Convert to OKF review. Never guessed. */
  let reviewer = $state(((): string => {
    try {
      return localStorage.getItem(REVIEWER_KEY) ?? ''
    } catch {
      return ''
    }
  })())
  function setReviewer(name: string) {
    reviewer = name.trim().replace(/^human:/, '').trim()
    try {
      localStorage.setItem(REVIEWER_KEY, reviewer)
    } catch {
      // No storage: the name lasts this run.
    }
  }
  /** A link in the rendered note: another note or image opens here, a web or mail address opens outside. */
  function openLink(goal: { kind: 'note'; rel: string } | { kind: 'external'; url: string }) {
    if (goal.kind === 'external') {
      void openUrl(goal.url).catch(() => (notice = `Could not open ${goal.url}.`))
      return
    }
    const targetNode = (listing?.nodes ?? []).find((n) => n.rel === goal.rel || n.rel.toLowerCase() === goal.rel.toLowerCase())
    if (targetNode) {
      if (targetNode.kind === 'Image') openImageViewer(targetNode.rel)
      else void openNote(targetNode.rel)
    } else {
      notice = `There is no note at ${goal.rel} yet.`
    }
  }
  /** The chat beside the note (Ctrl+L): whether it is open and how wide, both remembered. */
  const CHAT_OPEN_KEY = 'jott.chatOpen'
  let chatOpen = $state(typeof localStorage !== 'undefined' && localStorage.getItem(CHAT_OPEN_KEY) === '1')
  let chatPx = $state(
    clampChatWidth(Number((typeof localStorage !== 'undefined' && localStorage.getItem(CHAT_WIDTH_KEY)) || CHAT_DEFAULT), innerWidth),
  )
  let chatPanel = $state<ChatPanel>()
  let draggingChat = $state(false)
  function setChatOpen(open: boolean) {
    chatOpen = open
    try {
      localStorage.setItem(CHAT_OPEN_KEY, open ? '1' : '0')
    } catch {
      // No storage: the choice lasts this run.
    }
    if (open) void tick().then(() => chatPanel?.focusInput())
  }
  function startChatDrag(event: PointerEvent) {
    if (event.button !== 0) return
    ;(event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId)
    draggingChat = true
  }
  function moveChatDrag(event: PointerEvent) {
    if (draggingChat) chatPx = clampChatWidth(viewport.w - event.clientX, viewport.w)
  }
  function endChatDrag() {
    if (!draggingChat) return
    draggingChat = false
    try {
      localStorage.setItem(CHAT_WIDTH_KEY, String(chatPx))
    } catch {
      // No storage: the width lasts this run.
    }
  }
  /** Every note path in the folder, so the chat can turn a cited path into a link. */
  const notePaths = $derived(new Set((listing?.nodes ?? []).filter((n) => n.kind === 'Note' || n.kind === 'Generated').map((n) => n.rel)))
  /** Notes opened in this folder, newest first, for the empty pane. */
  let recentList = $state<string[]>([])
  $effect(() => {
    const vault = listing?.vault ?? null
    recentList = vault ? loadRecent(layoutStore, vault) : []
  })
  function remember(rel: string) {
    const vault = listing?.vault
    if (!vault) return
    recentList = pushRecent(recentList, rel)
    saveRecent(layoutStore, vault, recentList)
  }
  function rememberMove(from: string, to: string) {
    const vault = listing?.vault
    if (!vault) return
    recentList = renameRecent(recentList, from, to)
    saveRecent(layoutStore, vault, recentList)
  }
  /** The recent list as the empty pane shows it: notes that still exist, with when each was last changed. */
  const recentShown = $derived(
    recentList
      .map((rel) => listing?.nodes.find((node) => node.rel === rel))
      .filter((node): node is NonNullable<typeof node> => node !== undefined)
      .map((node) => ({ rel: node.rel, when: whenChanged(node.mtimeMs ?? null, Date.now()) })),
  )
  /** Backend warnings and offers the person already closed, so a re-list does not bring them back. */
  let dismissedWarnings = $state<Set<string>>(new Set())
  let offerDismissed = $state(false)
  /** The tree, so closing a note has somewhere to put the focus. Focusable with -1 rather than a tab stop: it is a
   *  destination for the keyboard, not another thing to tab through on the way to a note. */
  let treeHost = $state<HTMLElement | undefined>()

  const archivedCount = $derived(countArchivedOriginals(listing?.nodes ?? []))
  const visibleNodes = $derived(filterArchivedOriginals(listing?.nodes ?? [], showArchivedOriginals))
  const rows = $derived(flattenTree(sortTreeNodes(visibleNodes, treeSort), openFolders))
  /** A folder is "open" only while its parent is; `flattenTree` handles the hiding, this holds the wish. */
  const vaultName = $derived(listing ? basename(listing.vault) : null)
  /** Whether what is selected belongs to note-processor rather than to the person. The row menu already refuses these
   *  (`actionsFor` answers nothing); the toolbar has to agree with it, or the window offers two opposite answers
   *  about whether a file is touchable — and core's refusal, though correct, arrives only after the click. */
  const selectedIsGenerated = $derived(rows.find((row) => row.rel === selected)?.greyed ?? false)
  /** The open note's row, wherever it sits in the folder — `rows` holds only what is unfolded, so it is flattened from
   *  the whole listing for the top bar's embedded/indexed chip. */
  const selectedRow = $derived(
    selected === null ? null : (flattenTree((listing?.nodes ?? []).filter((n) => n.rel === selected), new Set()).at(0) ?? null),
  )
  /** The note being converted to OKF, while its dialog is open. */
  let okfFor = $state<string | null>(null)

  function actionLabel(action: TreeAction): string {
    switch (action) {
      case 'new-note':
        return 'New note here'
      case 'new-folder':
        return 'New folder here'
      case 'rename':
        return 'Rename  (F2)'
      case 'move':
        return 'Move to…'
      case 'delete':
        return 'Move to trash  (Delete)'
    }
  }

  /** The folders the registry remembers, minus the one already open: a recent that is current is noise. */
  const recents = $derived((registry?.recent ?? []).filter((folder) => folder !== listing?.vault))

  /** Adopt a freshly listed folder, and drop everything that was only ever true of the previous one.
   *
   *  "model ready", the consent card's facts and np's last refusal are statements about *this* folder's index.
   *  Carried across they let the window describe yesterday's download as a property of the folder someone just
   *  opened — which is the same class of claim this release exists to stop making. */
  function adopt(next: VaultListing) {
    const changedFolder = listing !== null && listing.vault !== next.vault
    listing = next
    if (changedFolder) {
      // A model was downloaded for one folder's index, and a search widened itself in one folder's results; carried
      // across they let the window describe yesterday's news as a property of the folder someone just opened — the
      // same class of claim v0.0.14 exists to stop making. Otherwise this is a re-list of the folder already on
      // screen, and its news stays.
      modelReady = null
      consentHelp = null
      lastRefusal = null
      consentOutcome = null
      serverAsk = null
      embedServer = null
      prefixOnce = false
      // The offer named one folder's model and one folder's waiting count. Carried across, the banner beside a second
      // folder quotes a `models.list` that was asked about the first.
      embeddingsOffer = null
      // The search answer on screen is note-processor's report about the folder it was asked in — `vectors`,
      // `indexed`, which words it widened. Carried across, the settings panel warns "this folder has no vectors yet"
      // about a folder Jott has never searched, and the results pane lists files that are not in this vault. The open
      // note goes with them: a `rel` means nothing in another folder, and leaving a dirty buffer attached after core
      // switched sessions is how one folder's typing ends up written into another's file.
      results = null
      searchQuery = ''
      hitQuery = ''
      selected = null
      selectedFolder = null
      note = null
      bufferVault = null
      findOpen = false
      showToday = false
      navStack = EMPTY_NAV
      noteHeadings = []
      noteLinks = null
      vaultExtras = { images: [], tags: [] }
      imageSummary = null
      pinnedRef = null
      relinkPlan = null
      clearVaultImageCache()
      // What np said about its model belongs to the folder that was asked about. Carrying `present: true` across into a
      // folder nobody has queried yet would light a green bead over a vault with no vectors at all.
      modelStatus = null
      modelAskedFor = null
      // The ranking model lives per folder too: np keeps one copy per workspace.
      reranker = null
      embedding = null
      switchingOnFor = null
      rerankerAskedFor = null
      reranking = false
    }

    // Every path that installs a listing comes through here, so this is where the embeddings offer is asked. It used
    // to be asked only by `refresh()`, which meant a folder that arrived by being *opened* — at startup or through the
    // picker — never asked about, and the banner that tells someone their notes are indexed but cannot be searched by
    // meaning had no way to appear until some later re-list happened to come along.
    void askOffer()
    void askModel()
    void askReranker()
    void askEmbedding()
    void readEmbedServer()
    void refreshVaultExtras()
    if (selected !== null) void refreshNoteLinks(selected)
  }

  async function refreshVaultExtras() {
    const vault = listing?.vault ?? null
    if (!vault) return
    try {
      const extras = await ipc.vaultIndexExtras()
      if ((listing?.vault ?? null) === vault) vaultExtras = extras
    } catch {
      // Optional command on test stubs.
    }
  }

  async function refreshNoteLinks(rel: string | null) {
    const vault = listing?.vault ?? null
    if (!vault) return
    try {
      const view = await ipc.listLinks(rel)
      if ((listing?.vault ?? null) === vault && selected === rel) noteLinks = view
    } catch {
      // Optional command on test stubs.
    }
  }

  function openImageViewer(rel: string, knownLinked?: string[]) {
    const linkedNotes = knownLinked ?? vaultExtras.images.find((i) => i.rel === rel)?.linkedNotes ?? []
    pinnedRef = { rel, kind: 'Image', linkedNotes }
    paletteOpen = false
  }

  function togglePinNote(rel: string) {
    if (pinnedRef?.kind === 'Note' && pinnedRef.rel === rel) {
      pinnedRef = null
    } else {
      pinnedRef = { rel, kind: 'Note', linkedNotes: [] }
    }
  }

  function openTodayView() {
    if (!listing) return
    showToday = true
    paletteOpen = false
  }

  function finishDayWithAi(day: string) {
    setChatOpen(true)
    notice = `Ask the chat to summarise ${day} and review open tasks before tomorrow.`
  }

  async function revealEntry(rel: string | null) {
    if (!listing) return
    try {
      const abs = await ipc.resolveEntryPath(rel)
      await revealItemInDir(abs)
    } catch {
      // Fallback path join if `resolve_entry_path` is unstubbed in a test environment.
      const sep = listing.vault.includes('\\') ? '\\' : '/'
      const fallback = rel ? `${listing.vault.replace(/[\\/]+$/, '')}${sep}${rel.replace(/\//g, sep)}` : listing.vault
      try {
        await revealItemInDir(fallback)
      } catch (e) {
        notice = errorText(e)
      }
    }
  }

  async function navigateHistory(delta: -1 | 1) {
    const stepped = stepNav(navStack, delta)
    if (!stepped.rel) return
    navStack = stepped.stack
    await openNote(stepped.rel, '', false)
  }

  async function applyRelinkEdits(edits: ipc.LinkRewrite[]) {
    if (edits.length === 0) return
    relinkBusy = true
    try {
      const touched = await ipc.applyRelink(edits)
      if (selected && touched.includes(selected)) {
        const fresh = await call(() => ipc.readNote(selected!))
        if (fresh) {
          note = fresh
          external = { text: fresh.text, token: ++externalToken }
          keptRel = null
        }
      }
      notice = `Updated links in ${touched.length} ${touched.length === 1 ? 'note' : 'notes'}.`
      await refresh()
      if (selected) void refreshNoteLinks(selected)
    } catch (e) {
      problem = errorText(e)
    } finally {
      relinkBusy = false
    }
  }

  async function openRecent(folder: string) {
    if (!folder) return
    const next = await call(() => ipc.openVault(folder))
    if (next) adopt(next)
  }

  function basename(path: string): string {
    const trimmed = path.replace(/[\\/]+$/, '')
    return trimmed.slice(Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\')) + 1) || trimmed
  }

  async function call<T>(what: () => Promise<T>): Promise<T | null> {
    try {
      problem = null
      return await what()
    } catch (error) {
      // Tauri hands back the serialized `IpcError`; its `message` is already a sentence for a person.
      const message = typeof error === 'object' && error !== null && 'message' in error ? String((error as { message: unknown }).message) : String(error)
      problem = message
      return null
    }
  }

  /** One pass fires several of these events, and each wants the tree again. A re-list is a walk of the whole
      folder — every note hashed that has not moved since it was last read — so three events in half a second
      used to mean three walks of the same unchanged bytes. The last one is the one worth having. */
  let relistTimer: ReturnType<typeof setTimeout> | undefined

  function scheduleRelist() {
    clearTimeout(relistTimer)
    relistTimer = setTimeout(() => void refresh(), 150)
  }

  async function refresh() {
    const next = await call(ipc.listVault)
    listing = next
    void askOffer()
    void askModel()
    void refreshVaultExtras()
  }

  /** Once per opened folder: is the model configured, and are its bytes on this disk? Unlike the offer, this is asked
      even when nothing is awaiting embedding — a status light has to be able to say "on" as well as "not bought yet".
      It reads np's settings file plus `models.list` over the pool's *reader*, so it cannot queue behind an embed in
      progress: when a download finishes, this is the call that learns about it. */
  async function askModel() {
    const vault = listing?.vault ?? null
    if (!vault || modelAskedFor === vault) return
    modelAskedFor = vault
    await readModel(vault)
  }

  /** Ask np about the model again, past the once-per-folder guard, and update the banner from what it says. While a
      fetch marker exists this runs every 1.5 s: one local pipe round trip to the reader child — no new process, no
      workspace walk — and it is what keeps the bar honest when a paint drops the progress events. */
  async function pollModel() {
    const vault = listing?.vault ?? null
    if (!vault) return
    await readModel(vault)
  }

  async function readModel(vault: string) {
    const answer = await call(ipc.embeddingsStatus)
    // The folder changed while np was answering — and `models.list` goes to the reader connection, which may have had to
    // start that child first, so "while" can be seconds. A late answer about the previous folder would otherwise land on
    // top of the new folder's own (search has the same guard for the same reason, since 0.0.12), and because
    // `modelAskedFor` already names the new folder nothing would re-ask until an event happened to come along.
    if (listing?.vault !== vault) return
    // A read that failed (a timeout behind a search on the reader, say) is "could not ask", not "nothing is
    // downloading": keep the last reading, or a bar that was drawing correctly vanishes mid-download (issue #33).
    if (answer === null) return
    modelStatus = answer
    const reading = readMarker(downloadWatch, answer?.downloading ?? null)
    downloadWatch = reading.state
    // Only ever np's own figures, from the reading that earned them: a banner about bytes that stopped moving would
    // describe a download nobody is running (`lib/downloadWatch.ts` explains why a marker alone proves nothing).
    downloadShown = reading.show ? (answer?.downloading ?? null) : null
  }

  // Deliberately keyed on "is there a marker", not on the marker object: an object would re-create the timer on every
  // poll and turn a steady 1.5 s rhythm into a race with itself.
  $effect(() => {
    const running = (modelStatus?.downloading ?? null) !== null || watchingForDownload
    if (!running) return
    const timer = setInterval(() => {
      if (watchingForDownload && Date.now() > watchUntil) watchingForDownload = false
      void pollModel()
    }, 1500)
    return () => clearInterval(timer)
  })

  /** Polling on intent (issue #33): after anything that starts indexing, watch for a download for half a minute
   *  whatever the first reading said. np writes its fetch marker a moment *after* the walk begins, and a bar that
   *  only starts once a lucky reading caught that marker was the bar a tester had to click around to make appear. */
  let watchingForDownload = $state(false)
  let watchUntil = 0
  const WATCH_MS = 30_000

  /** Start a pass over the folder, and watch for the download it may begin. Every "index now" in the window goes here. */
  async function indexNow() {
    watchUntil = Date.now() + WATCH_MS
    watchingForDownload = true
    await call(ipc.ingestAll)
  }

  /** Once per opened vault: is there still a download to talk about? Asked here rather than assumed from the
      tree, because "not embedded" has two causes with opposite answers — the bytes are on disk and embedding
      is merely owed work, or nobody has ever agreed to fetch them. Only np knows which (§18.6). */
  async function askOffer() {
    const vault = listing?.vault ?? null
    // Nothing awaiting vectors, nothing to offer. This is also what keeps a folder that merely *opened* from
    // asking np a question — and asking means starting the second connection, which is ~8 MB parked for a
    // dialog nobody is being shown (0.0.8's ruling on lazy connections, applied to my own new call site).
    if (!vault || offerAskedFor === vault || awaitingEmbed === 0) return
    offerAskedFor = vault
    embeddingsOffer = await call(ipc.embeddingsOffer)
  }

  /** Once per opened folder, with reranking on: where the ranking model stands. Only asked — a download starts from its
      button in Settings → Models and nowhere else. With reranking off, nothing is asked: the model is not needed. */
  async function askReranker() {
    const vault = listing?.vault ?? null
    if (!vault || !rerankOn || rerankerAskedFor === vault) return
    rerankerAskedFor = vault
    await readReranker(vault)
  }

  /** Once per opened folder, and only while the first-start card could still be due: whether the embedding model is
      here. Somebody who has dismissed the card does not pay for the question until they open Settings. */
  async function askEmbedding() {
    const vault = listing?.vault ?? null
    if (!vault || modelsIntroSeen) return
    await readEmbedding(vault)
  }

  async function readEmbedding(vault: string, ask: () => Promise<ipc.EmbeddingModelStatus> = ipc.embeddingModel) {
    let answer: ipc.EmbeddingModelStatus | null = null
    try {
      answer = await ask()
    } catch {
      return
    }
    if (listing?.vault !== vault) return
    embedding = answer
    // Pressing Download was the consent: once the bytes are here, embeddings are switched on, once.
    if (needsSwitchingOn(answer) && switchingOnFor !== vault) {
      switchingOnFor = vault
      await answerConsent(true)
      await readEmbedding(vault)
    }
  }

  /** Settings → Models' Download and Try again. */
  async function downloadModel(which: 'embedding' | 'reranker') {
    const vault = listing?.vault ?? null
    if (!vault) return
    dismissModelsIntro()
    if (which === 'embedding') await readEmbedding(vault, ipc.downloadEmbeddingModel)
    else {
      rerankerAskedFor = vault
      await readReranker(vault, ipc.prepareReranker)
    }
  }

  async function cancelModel(which: 'embedding' | 'reranker') {
    const vault = listing?.vault ?? null
    if (!vault) return
    await call(() => ipc.cancelModelDownload(which))
    if (which === 'embedding') await readEmbedding(vault)
    else await readReranker(vault)
  }

  function dismissModelsIntro() {
    modelsIntroSeen = true
    try {
      localStorage.setItem(MODELS_INTRO_KEY, '1')
    } catch {
      // Storage refused: the card goes for this session, and may ask once more next time.
    }
  }

  // While an embedding download runs, ask again every 1.5 s, the same rhythm as the ranking model's.
  $effect(() => {
    if (!modelsMoving(embedding, null)) return
    const timer = setInterval(() => {
      const vault = listing?.vault ?? null
      if (vault) void readEmbedding(vault)
    }, 1500)
    return () => clearInterval(timer)
  })

  /** The ranking model's status, without the `problem` banner: a status line that fails is not the window failing. */
  async function readReranker(vault: string, ask: () => Promise<ipc.RerankerStatus> = ipc.rerankerStatus) {
    let answer: ipc.RerankerStatus | null = null
    try {
      answer = await ask()
    } catch {
      return
    }
    // Same guard as the model dot: a late answer about the previous folder must not land on this one.
    if (listing?.vault !== vault) return
    reranker = answer
  }

  // While Jott's own download or install runs, or np reports a marker for one, ask again every 1.5 s — that is what
  // moves the progress line and notices the end. Keyed on "is something happening", not on the object, so the timer
  // is not recreated on every reading.
  $effect(() => {
    const active = reranker !== null && (reranker.busy !== null || reranker.downloading !== null)
    if (!active) return
    const timer = setInterval(() => {
      const vault = listing?.vault ?? null
      if (vault) void readReranker(vault)
    }, 1500)
    return () => clearInterval(timer)
  })

  async function openVault(path: string) {
    const next = await call(() => ipc.openVault(path))
    if (next) {
      adopt(next)
      openFolders = new Set()
      selected = null
      note = null
    }
  }

  /** The card's sentences. Empty means np is ready to embed, and the card stays out of the way — emptiness is
      decided in `consentHelp.ts`, where it is tested, rather than in markup. */
  /** Whether the card may point at Settings → Models. Two gaps say no: a file np cannot parse (nothing can be written
      until somebody edits it by hand) and an engine Jott does not recognise — pressing Allow there would overwrite a
      choice this window has no business touching. */
  const cardCanAllow = $derived(
    consentHelp !== null && consentHelp.gap !== 'providerOther' && consentHelp.gap !== 'configUnreadable',
  )

  const cardFacts = $derived(
    consentHelp
      ? {
          help: consentHelp,
          refusal: lastRefusal,
          outcome: consentOutcome,
          server: embedServer
            ? { ready: embedServer.ready, inUse: embedServer.inUse, host: embedServer.host, place: embedServer.place, model: embedServer.settings.model }
            : null,
        }
      : null,
  )
  const cardLines = $derived(cardFacts ? cardSentences(cardFacts) : [])
  /** The card's way forward is the embedding server that is already set up, not a download. */
  const cardUsesServer = $derived(cardFacts !== null && cardOffersServer(cardFacts))

  /** What the folder needs from the person, if anything: the words at the foot of the sidebar and the popover's button. */
  const need = $derived<Need | null>(
    listing === null
      ? null
      : needFor({
          serverAsk: serverAsk ? { host: serverAsk.host ?? null } : null,
          serverReady: embedServer?.ready ?? false,
          serverHost: embedServer?.host ?? null,
          serverInUse: embedServer?.inUse ?? false,
          modelAsked: consent !== null,
          cardShown: cardLines.length > 0,
        }),
  )

  function answerNeed(action: Need['action']) {
    statusOpen = false
    if (action === 'allowServer') void allowServer()
    else if (action === 'useServer') void useServerHere()
    else void openSettings(action === 'models' ? 'models' : 'endpoints')
  }

  async function readConsentHelp() {
    // The panel distinguishes "still reading" from "read, and there is nothing to say": the two looked identical, and
    // the panel printed the first one forever — including after a failed read.
    embeddingsLoading = true
    try {
      consentHelp = await call(ipc.embeddingsHelp)
    } finally {
      embeddingsLoading = false
    }
  }


  /** The banner is up; this is only for the window nobody is looking at.
   *
   * Permission is asked for once, here, at the moment it is first useful — not at startup, where a dialog would
   * stand between a person and their notes. Anything that goes wrong (no notifier, a denied permission, a webview
   * without the plugin) leaves the banner as the announcement, which was always the primary one (§4).
   */
  async function announceModelReady(fetched: FetchedRecord) {
    if (notifyRefused) return
    try {
      let permission: Permission = (await isPermissionGranted()) ? 'granted' : 'not-determined'
      if (permission === 'not-determined') {
        permission = (await requestPermission()) === 'granted' ? 'granted' : 'denied'
        // Remembered, because the second ask would be the same question with a worse answer: somebody who said no to
        // notifications should not be asked again by every model that finishes downloading.
        if (permission === 'denied') notifyRefused = true
      }
      if (!shouldNotify(await getCurrentWindow().isFocused(), permission)) return
      sendNotification({ title: 'Jott', body: notifyBody(fetched.id) })
    } catch {
      // No notifier, or the webview refused to answer. The banner stays; nothing else changes.
    }
  }

  /** "Try again" after editing np's settings in another window: re-run the pass, then read the settings again. */
  async function retryEmbeddings() {
    await indexNow()
    await readConsentHelp()
    await refresh()
  }

  async function openNote(rel: string, fromQuery = '', recordNav = true) {
    const targetNode = listing?.nodes.find((n) => n.rel === rel)
    if (targetNode?.kind === 'Image' || (!targetNode && isRasterImageName(rel))) {
      openImageViewer(rel)
      return
    }
    const content = await call(() => ipc.readNote(rel))
    if (!content) return
    showToday = false
    note = isArchivedOriginalPath(rel) ? { ...content, readonly: true } : content
    selected = rel
    if (recordNav) navStack = pushNav(navStack, rel)
    remember(rel)
    paletteOpen = false
    selectedFolder = null
    bufferVault = listing?.vault ?? null
    modelReady = null
    hitQuery = fromQuery
    noteHeadings = []
    noteLinks = null
    void refreshNoteLinks(rel)
  }



  function toggleFolder(rel: string) {
    const next = new Set(openFolders)
    if (next.has(rel)) next.delete(rel)
    else next.add(rel)
    openFolders = next
  }

  /**
   * A write that came from the editor. Deliberately not wrapped in `call`: the editor has to see a failed
   * save to keep its own state honest, and the sentence travels back with the rejection (§4).
   */
  /** Whether a write from the editor still belongs to the folder on screen (§18.13's per-folder mirror, §9's
   *  "write it where it lives"). Opening another folder clears the selection, so this is a second line of defence
   *  rather than the only one — and the ordering that makes it necessary is real: `open_vault` switches core's
   *  session before the new listing arrives, so an editor destroyed by that switch would otherwise file its text in
   *  the wrong folder. */
  function bufferStillInPlace(): boolean {
    return bufferVault === null || listing === null || bufferVault === listing.vault
  }

  async function saveThroughCommand(rel: string, text: string) {
    // No folder check is needed here because switching folders destroys the editor (`adopt` clears the selection),
    // and a destroyed view cannot reach this function — `saveNow` returns as soon as it has no view. The mirror path
    // below does need one: it fires from teardown, which is exactly the moment the session has already moved on.
    const result = await ipc.saveNote(rel, text)
    // The answer's hash is of the bytes that landed, so the buffer can stop calling itself unsaved.
    if (selected === rel && note) note = { ...note, diskHash: result.hash, diskMtimeMs: result.mtimeMs }
    return result
  }

  /** Both versions and which np file this run picked. Fetched once, whoever asks: the drawer needs the Jott
      version for "copy details" too, and opening it should not be a second round trip to the same facts. */
  async function loadAbout(): Promise<void> {
    if (about || aboutLoading) return
    aboutLoading = true
    about = await call(() => ipc.appInfo())
    aboutLoading = false
  }

  /** About is a section of Settings. */
  async function openAbout() {
    await openSettings('about')
  }

  async function openDiagnostics() {
    // About goes away as the drawer arrives. The drawer is a row of the window rather than an overlay, so a panel left
    // open would sit over it behind a dimming scrim — over the rows the person pressed the button to read. One thing on
    // screen at a time, and the way back is Ctrl+Shift+D either way.
    showSettings = false
    paletteOpen = false
    showDiagnostics = true
    void loadAbout()
    // Asked again every time it opens. The queue and the counts are facts about right now, and a drawer stuck on
    // the numbers from ten minutes ago is precisely how a debugging screen loses its credibility.
    snapshot = await call(ipc.diagnostics)
  }

  /** The window's whole keyboard, decided by `shortcuts.ts` so one table says what every binding does. */
  async function onWindowKey(event: KeyboardEvent) {
    const shortcut = shortcutFor(event)
    if (shortcut !== null) {
      // Ctrl+S inside the editor is CodeMirror's own binding and it already prevented this event; asking again
      // would save a second time, which is at best a wasted round trip to np.
      if (shortcut === 'save' && note?.readonly) {
        // The refusal is core's to make and it does make it — but a keystroke that appears to do nothing is worse
        // than one that says why, and "why" here is one sentence about whose file this is.
        event.preventDefault()
        notice = `${note.rel} is note-processor's own index; it cannot be edited in Jott.`
        return
      }
      if (shortcut === 'save') {
        // Ask before preventing: the editor's own binding has already taken the key when it has focus, and a second
        // save for one keystroke is its own bug.
        const alreadyHandled = event.defaultPrevented
        event.preventDefault()
        if (!alreadyHandled) saveSignal += 1
        return
      }
      if (shortcut === 'chat') {
        event.preventDefault()
        setChatOpen(!chatOpen)
        return
      }
      if (shortcut === 'toggle-reading') {
        event.preventDefault()
        if (selected !== null) setEditorSettings({ mode: toggleReading(editorSettings.mode, lastEditing) })
        return
      }
      if (shortcut === 'close-drawer') {
        const step = escapeAction({
          paletteOpen,
          menuOpen: menu !== null || statusOpen || vaultMenuOpen || noteMenuOpen || okfMenuOpen || outlineMenuOpen,
          settingsOpen: showSettings,
          aboutOpen: false,
          dialogOpen:
            dialog !== null ||
            confirmDelete !== null ||
            relinkPlan !== null ||
            showVersions ||
            okfFor !== null ||
            okfBundleOpen ||
            okfClusterOpen ||
            okfImportOpen,
          findOpen,
          drawerOpen: showDiagnostics,
          noteOpen: selected !== null,
          typing: isTypingTarget(event.target),
        })
        if (step === 'palette') paletteOpen = false
        else if (step === 'menu') {
          menu = null
          statusOpen = false
          vaultMenuOpen = false
          noteMenuOpen = false
          okfMenuOpen = false
          outlineMenuOpen = false
        } else if (step === 'settings') showSettings = false
        else if (step === 'dialog') {
          dialog = null
          confirmDelete = null
          dialogSaid = null
          relinkPlan = null
          showVersions = false
        } else if (step === 'find') {
          findOpen = false
        } else if (step === 'drawer') {
          showDiagnostics = false
        } else if (hitQuery !== '') {
          hitQuery = ''
        }
        return
      }
      event.preventDefault()
      if (shortcut === 'nav-back') {
        await navigateHistory(-1)
        return
      }
      if (shortcut === 'nav-forward') {
        await navigateHistory(1)
        return
      }
      if (shortcut === 'today') {
        if (listing !== null) openTodayView()
        return
      }
      if (shortcut === 'find') {
        if (selected !== null && !showToday) editorRef?.openFind()
        else openPalette()
        return
      }
      if (shortcut === 'settings') {
        // Ctrl+comma, the key every desktop app already uses for this. The panel is where the search choices live, and
        // a person looking for them should not have to find the checkbox beside the search box first.
        if (showSettings) showSettings = false
        else await openSettings()
        return
      }
      if (shortcut === 'diagnostics') {
        // Ctrl+Shift+D, because "show me what the backend did" should not need a menu tour — and because the
        // alternative somebody reaches for otherwise is the log file, in a text editor, at 11pm.
        if (showDiagnostics) showDiagnostics = false
        else await openDiagnostics()
        return
      }
      if (shortcut === 'search' || shortcut === 'palette') {
        openPalette()
        return
      }
      if (shortcut === 'commands') {
        openPalette('>')
        return
      }
      if (shortcut === 'toggle-sidebar') {
        toggleSidebar()
        return
      }
      if (shortcut === 'close-note') {
        closeNote()
        return
      }
      if (shortcut === 'new-note') createInToolbar('new')
      else if (shortcut === 'new-folder') createInToolbar('folder')
      else runAction('rename')
      return
    }

    // F2 and Delete belong to the selected row — and stop belonging to it the moment focus is somewhere someone
    // is typing, where those keys mean "type this".
    const bare = bareKeyFor(event)
    if (bare !== null && selected !== null && !isTypingTarget(event.target)) {
      event.preventDefault()
      runAction(bare)
    }
  }

  /** Open the palette. `>` starts it in command mode; otherwise it keeps the last query, selected. */
  function openPalette(start: string | null = null) {
    if (start !== null && start !== searchQuery) {
      searchQuery = start
      onQueryInput()
    }
    menu = null
    statusOpen = false
    paletteOpen = true
  }

  const commands = $derived(
    commandList({
      vaultOpen: listing !== null,
      noteEditable: selected !== null && !selectedIsGenerated && !(note?.readonly ?? false),
      noteOpen: selected !== null,
      versionsOn: historyState?.enabled ?? false,
      canAllowEmbeddings: cardCanAllow || consent !== null || (embeddingsOffer !== null && awaitingEmbed > 0),
      recents: recents.map((path) => ({ path, name: basename(path) })),
      view: selected !== null ? { mode: editorSettings.mode, toolbar: editorSettings.toolbar } : undefined,
      archivedCount,
      showArchived: showArchivedOriginals,
    }),
  )

  /** A command chosen in the palette. Each one is the same function a button, a menu or a key would call. */
  function runCommand(id: CommandId) {
    paletteOpen = false
    if (id.startsWith('recent:')) {
      void openRecent(id.slice('recent:'.length))
      return
    }
    if (id.startsWith('view:')) {
      setEditorSettings({ mode: id.slice('view:'.length) as ViewMode })
      return
    }
    switch (id) {
      case 'toggle-toolbar':
        setEditorSettings({ toolbar: !editorSettings.toolbar })
        return
      case 'make-okf':
        makingOkf = true
        return
      case 'okf-restructure':
        if (selected !== null) okfFor = selected
        return
      case 'okf-cluster':
        okfClusterOpen = true
        return
      case 'okf-import':
        okfImportOpen = true
        return
      case 'okf-bundle':
        okfBundleOpen = true
        return
      case 'toggle-archived':
        showArchivedOriginals = !showArchivedOriginals
        return
      case 'new-note':
        createInToolbar('new')
        return
      case 'new-folder':
        createInToolbar('folder')
        return
      case 'today':
        openTodayView()
        return
      case 'find':
        if (selected !== null) editorRef?.openFind()
        return
      case 'pin':
        if (selected !== null) togglePinNote(selected)
        return
      case 'reveal':
        void revealEntry(selected)
        return
      case 'rename':
      case 'move':
      case 'delete':
        runAction(id, selected)
        return
      case 'close':
        closeNote()
        return
      case 'versions':
        void openVersions()
        return
      case 'toggle-sidebar':
        toggleSidebar()
        return
      case 'chat':
        setChatOpen(true)
        return
      case 'open-folder':
        void pickFolder()
        return
      case 'settings':
        void openSettings()
        return
      case 'about':
        void openAbout()
        return
      case 'diagnostics':
        void openDiagnostics()
        return
      case 'index-now':
        void indexNow()
        return
      case 'allow-embeddings':
        void openSettings('models')
        return
    }
  }

  /** Submit the question on screen: create, rename or move, as the dialog says. */
  function submitDialog() {
    const value = dialog?.value.trim() ?? ''
    if (!value || !dialog) return
    // Nowhere to put it: keep the name, keep the card, send nothing. The sentence on the card is the whole answer.
    if (dialog.blocked) return
    if (dialog.kind === 'new') void createNote(value, dialog.folder ?? '')
    else if (dialog.kind === 'folder') void createFolder(prefixed(dialog, value))
    else if (dialog.kind === 'move' && dialog.rel) void moveEntry(dialog.rel, moveTo(dialog.rel, value))
    else void renameEntry(value)
  }

  function cancelDialog() {
    dialog = null
    confirmDelete = null
    dialogSaid = null
  }

  /** One place turns an intention into a dialog or a command, whether it came from the menu, a button or a key. */
  function runAction(action: TreeAction, on?: string | null) {
    // Whatever was refused in the dialog before this one stays out of it. A sentence from an older intention, printed
    // above a field nobody has typed into yet, is a stale report beside a fresh question — the same class of carry-over
    // this window already prevents three times over in `adopt`.
    dialogSaid = null
    // Which row the intention is about: the one the menu was opened on, else the selected one. Read before `menu`
    // is cleared, or every action would silently fall back to the root of the vault.
    const row = rowFor(on === undefined ? menu?.rel ?? null : on)
    menu = null
    switch (action) {
      case 'new-note':
        dialog = { kind: 'new', value: suggestedName(targetFolder(row)), folder: targetFolder(row), blocked: createBlocked(listing !== null) }
        return
      case 'new-folder':
        dialog = { kind: 'folder', value: '', folder: targetFolder(row), blocked: createBlocked(listing !== null) }
        return
      case 'rename':
        if (selected === null) return
        dialog = { kind: 'rename', value: selected }
        return
      case 'move':
        if (selected === null) return
        dialog = { kind: 'move', value: '', rel: selected, newFolder: '' }
        dialogSaid = null
        return
      case 'delete':
        if (selected === null) return
        confirmDelete = selected
        return
    }
  }

  /** The row a menu was opened on, or the selected one when the action came from a key. */
  function rowFor(rel: string | null) {
    const which = rel ?? selected
    return which === null ? null : rows.find((candidate) => candidate.rel === which) ?? null
  }

  function openMenu(rel: string | null, x: number, y: number) {
    if (rel !== null) selected = rel
    menu = { rel, x, y }
  }

  async function pickFolder() {
    // `null` is a cancelled dialog, not a failure: whatever was on screen stays as it was.
    const next = await call(ipc.pickVault)
    if (!next) return
    adopt(next)
    // A dialog that was waiting on this folder can go on: the name typed is kept, so picking finishes the intention
    // instead of starting it over.
    if (dialog) dialog = { ...dialog, blocked: null }
    openFolders = new Set()
    selected = null
    note = null
  }

  /** Stop looking at this note. It writes nothing and forgets nothing: an unsaved buffer stays mirrored in core
   *  (§18.13), so closing a window is not a decision about somebody's typing — it is only putting it out of sight.
   *
   *  One function because the button and Escape must not be able to disagree about what "close" means. */
  function closeNote() {
    if (selected === null && !showToday) return
    showToday = false
    findOpen = false
    selected = null
    selectedFolder = null
    note = null
    noteHeadings = []
    noteLinks = null
    // The marks came from a search hit; with no note open there is nothing for them to be on.
    hitQuery = ''
    // Focus goes back where the next intention is most likely to come from, rather than to nothing at all — which is
    // also what makes Escape feel like a way out rather than a dead end.
    treeHost?.focus()
  }

  /** §18.13's two answers. Both take the offer off screen; only *discard* touches the mirror file, since
   * using it means the next save overwrites it with the same bytes anyway. */
  function useMirror() {
    if (!note?.mirrored) return
    external = { text: note.mirrored.text, token: ++externalToken }
    note = withoutMirror(note)
  }

  function discardMirror() {
    if (!note?.mirrored) return
    void ipc.discardMirror(note.rel)
    note = withoutMirror(note)
  }

  function withoutMirror(content: NoteContent): NoteContent {
    return {
      rel: content.rel,
      text: content.text,
      hash: content.hash,
      diskHash: content.diskHash,
      diskMtimeMs: content.diskMtimeMs,
      mirrored: undefined,
    }
  }

  function reportPhase(phase: SavePhase) {
    editorPhase = phase
  }

  async function onVaultChanged(rel: string) {
    if (rel === selected) {
      const fresh = await call(() => ipc.readNote(rel))
      if (!fresh) return
      if (editorPhase === 'clean' || editorPhase === 'saved') {
        // §14: nothing of ours is at risk, so the file simply wins and says nothing about it.
        note = fresh
        external = { text: fresh.text, token: ++externalToken }
        keptRel = null
      } else {
        // Something is unsaved. Update what the disk says and let the editor's own phase raise the banner.
        note = { ...(note as NoteContent), diskHash: fresh.diskHash, diskMtimeMs: fresh.diskMtimeMs }
      }
      return
    }
    await refresh()
  }

  /** The chat model wrote a note. Our own writes never come back as an outside change (`SelfWrites`), so the chat says
   *  so itself: the open note reloads the way an outside edit does, and the tree is listed again for new notes. */
  async function onChatChanged(rel: string) {
    if (rel === selected) await onVaultChanged(rel)
    scheduleRelist()
  }

  /** The text Convert to OKF sends: the note as it is on disk, after unsaved typing has been saved, so what the
   *  model converts is what the person sees. */
  async function okfText(rel: string): Promise<string> {
    if (rel === selected && editorPhase === 'conflict') {
      // Unsaved typing over a file that changed on disk: sending either would lose the other, so neither is sent.
      throw new Error('This note changed on disk while you had unsaved changes. Resolve that in the editor first, then convert it.')
    }
    if (rel === selected && (editorPhase === 'dirty' || editorPhase === 'saving')) {
      saveSignal += 1
      for (let waited = 0; waited < 5000 && (editorPhase === 'dirty' || editorPhase === 'saving'); waited += 50) {
        await new Promise((resolve) => setTimeout(resolve, 50))
      }
      if (editorPhase === 'dirty' || editorPhase === 'saving' || editorPhase === 'conflict') {
        throw new Error('The note has changes that could not be saved, so it was not sent. Save it and try again.')
      }
    }
    return (await ipc.readNote(rel)).text
  }

  /** Replace the note with the converted text the person approved, and show it in the editor at once. */
  async function applyOkf(rel: string, text: string, reviewed: boolean) {
    await ipc.saveNote(rel, text)
    if (rel === selected) {
      const fresh = await ipc.readNote(rel)
      note = fresh
      external = { text: fresh.text, token: ++externalToken }
      keptRel = null
    }
    notice = reviewed ? `${rel} is now an OKF concept, marked as reviewed by you.` : `${rel} is now an OKF concept, not yet reviewed.`
    scheduleRelist()
  }

  /** Keep the original and write the converted text beside it. */
  async function copyOkf(rel: string, text: string, reviewed: boolean) {
    const to = copyPath(rel, new Set((listing?.nodes ?? []).map((n) => n.rel)))
    await ipc.createNote(to)
    await ipc.saveNote(to, text)
    await refresh()
    await openNote(to)
    notice = `Saved the ${reviewed ? 'reviewed ' : ''}OKF version as ${to}; ${rel} is unchanged.`
  }

  function unfoldParents(rel: string) {
    const parts = rel.split('/').slice(0, -1)
    if (parts.length === 0) return
    const next = new Set(openFolders)
    for (let i = 1; i <= parts.length; i++) {
      next.add(parts.slice(0, i).join('/'))
    }
    openFolders = next
  }

  async function filedOkf(sourceRel: string, outcome: ipc.OkfFiledOutcome, reviewed: boolean) {
    if (outcome.archivedTo && outcome.conceptRel !== sourceRel) {
      navStack = renameInNav(navStack, sourceRel, outcome.conceptRel)
      if (pinnedRef?.kind === 'Note' && pinnedRef.rel === sourceRel) {
        pinnedRef = { ...pinnedRef, rel: outcome.conceptRel }
      }
    }
    unfoldParents(outcome.conceptRel)
    await refresh()
    await openNote(outcome.conceptRel, '', false)
    if (outcome.ambiguousLinks.length > 0) {
      relinkPlan = { from: sourceRel, to: outcome.conceptRel, edits: outcome.ambiguousLinks }
    }
    const details: string[] = []
    if (outcome.archivedTo && outcome.conceptRel !== sourceRel) details.push('original archived')
    if (outcome.relinked.length > 0) {
      details.push(`${outcome.relinked.length} note${outcome.relinked.length === 1 ? '' : 's'} relinked`)
    }
    const suffix = details.length > 0 ? ` (${details.join(', ')})` : ''
    const verb = outcome.merged ? 'Merged' : 'Filed'
    notice = `${verb} ${reviewed ? 'reviewed ' : ''}OKF concept at ${outcome.conceptRel}${suffix}.`
  }

  async function clusteredOkf(written: ipc.OkfClusterWritten) {
    if (written.concepts[0]) unfoldParents(written.concepts[0])
    await refresh()
    if (written.concepts[0]) await openNote(written.concepts[0])
    if (written.ambiguousLinks.length > 0) {
      relinkPlan = {
        from: 'clustered notes',
        to: written.concepts[0] ?? `${written.bundle}/`,
        edits: written.ambiguousLinks,
      }
    }
    const details: string[] = []
    if (written.archived.length > 0) {
      details.push(`${written.archived.length} original${written.archived.length === 1 ? '' : 's'} archived`)
    }
    if (written.relinked.length > 0) {
      details.push(`${written.relinked.length} note${written.relinked.length === 1 ? '' : 's'} relinked`)
    }
    const suffix = details.length > 0 ? ` (${details.join(', ')})` : ''
    notice = `Clustered ${written.concepts.length} OKF concept${written.concepts.length === 1 ? '' : 's'} into ${written.bundle}/${suffix}.`
  }

  /** Counts up with every request so a late answer can be recognised as late. */
  let searchSeq = 0

  async function runSearch() {
    const query = searchQuery.trim()
    if (!query) {
      results = null
      searching = false
      reranking = false
      return
    }
    const seq = ++searchSeq
    searching = true
    reranking = false
    const prefix = prefixOn || prefixOnce
    const answer = await call(() => ipc.searchVault(query, 12, prefix, searchMode, false))
    // Typing "abc" fires three requests and np is free to answer them in any order. Without this guard the slowest
    // one wins, which reads as the search box ignoring what you typed last.
    if (!searchIsCurrent(seq, searchSeq)) return
    results = answer
    retrievalResults = answer
    rerankedResults = null
    ownOrder = false
    searching = false

    // The second step. Retrieval's list is on screen already; the ranking model costs np seconds per search (it loads
    // per request), so it reorders that list when it is done instead of holding the first answer back. Skipped where
    // it cannot change anything: one hit or none, or an np without the stage.
    if (!answer || !rerankOn || answer.hits.length < 2 || reranker?.supported === false) return
    reranking = true
    let reranked: SearchResults | null = null
    try {
      reranked = await ipc.searchVault(query, 12, prefix, searchMode, true)
    } catch {
      // The list on screen is a good answer already; a failed second step keeps it rather than replacing it with an
      // error about a step somebody did not have to wait for.
    }
    if (!searchIsCurrent(seq, searchSeq)) return
    reranking = false
    if (reranked) {
      rerankedResults = reranked
      // Someone who already asked for the search's own order keeps seeing it; the reorder waits behind the button.
      if (!ownOrder) results = reranked
    }
  }

  /** Both lists of the last search: retrieval's own, and the ranking model's reorder of it. Kept side by side so
   *  "show the search's own order" (issue #34) is a swap on screen, not another request to np. */
  let retrievalResults = $state<SearchResults | null>(null)
  let rerankedResults = $state<SearchResults | null>(null)
  let ownOrder = $state(false)

  function toggleOwnOrder() {
    ownOrder = !ownOrder
    results = ownOrder ? retrievalResults : (rerankedResults ?? retrievalResults)
  }

  /** The panel's *how search matches* choice. Saved and re-run at once, for the same reason as the toggle: someone
   *  changing a search setting wants to see what it does to the query in the box, not to the next one they type. */
  function chooseMode(mode: SearchMode) {
    searchMode = mode
    saveMode(typeof localStorage === 'undefined' ? null : localStorage, mode)
    // A one-off widening belongs to the answer it was offered against; changing engine is a new question.
    prefixOnce = false
    if (searchQuery.trim()) void runSearch()
  }

  /** The same choice made from the panel rather than the box: one writer per key, one re-run either way. */
  function choosePrefix(on: boolean) {
    prefixOn = on
    savePrefix(typeof localStorage === 'undefined' ? null : localStorage, on)
    if (searchQuery.trim()) void runSearch()
  }

  /** The panel's reranking switch. It only asks where the model stands; the download is Settings → Models' button. */
  function chooseRerank(on: boolean) {
    rerankOn = on
    saveRerank(typeof localStorage === 'undefined' ? null : localStorage, on)
    const vault = listing?.vault ?? null
    if (on && vault) {
      rerankerAskedFor = vault
      void readReranker(vault)
    }
    if (searchQuery.trim()) void runSearch()
  }

  /** The by-hand path: pick the file somebody downloaded, and np checks it against its pin before accepting it. */
  async function installRerankerFile() {
    const vault = listing?.vault ?? null
    if (!vault || rerankerInstalling) return
    let file: string | null = null
    try {
      file = await ipc.pickRerankerFile()
    } catch {
      return
    }
    if (!file) return
    rerankerInstalling = true
    try {
      await readReranker(vault, () => ipc.installReranker(file as string))
    } finally {
      rerankerInstalling = false
    }
    if (reranker?.present && searchQuery.trim()) void runSearch()
  }

  /** The Advanced setting: how many top results the model reorders, written into np's own config. */
  async function chooseTopN(n: number) {
    const vault = listing?.vault ?? null
    const done = await call(() => ipc.setRerankTopN(n))
    if (done && vault) await readReranker(vault)
    if (done && searchQuery.trim()) void runSearch()
  }

  async function openSettings(section: string | null = null) {
    settingsSection = section
    showSettings = true
    paletteOpen = false
    statusOpen = false
    void loadAbout()
    // Read what note-processor has recorded when the panel opens rather than trusting an older card: this is the
    // place somebody comes to find out what is switched on, and the file may have been edited since we last looked.
    void readConsentHelp()
    const vault = listing?.vault ?? null
    if (vault) {
      void readReranker(vault)
      void readEmbedding(vault)
    }
  }

  function errorText(error: unknown): string {
    return typeof error === 'object' && error !== null && 'message' in error ? String((error as { message: unknown }).message) : String(error)
  }

  /** Versions and sync, as core sees them now. Quiet on failure: the section says "looking for git" until it knows. */
  async function readHistory() {
    const vault = listing?.vault ?? null
    if (!vault) {
      historyState = null
      return
    }
    try {
      const answer = await ipc.historyStatus()
      // A late answer about the previous folder must not land on this one.
      if (listing?.vault === vault) historyState = answer
    } catch {
      // No session yet, or core refused; the next open of the panel asks again.
    }
  }

  // Asked when a folder opens (the editor's Versions button depends on it) and whenever the panel opens.
  $effect(() => {
    void listing?.vault
    historyState = null
    historyError = null
    void readHistory()
  })
  $effect(() => {
    if (showSettings) {
      void readHistory()
      // The section is right there now; the hint has done its job.
      if (!historyHintSeen) dismissHistoryHint()
    }
  })

  function runHistory(action: HistoryAction): Promise<ipc.HistoryStatus> {
    switch (action.kind) {
      case 'checkGit':
        return ipc.historyCheckGit()
      case 'setGitPath':
        return ipc.historySetGitPath(action.path)
      case 'enable':
        return ipc.historyEnable()
      case 'disable':
        return ipc.historyDisable()
      case 'identity':
        return ipc.historySetIdentity(action.name, action.email)
      case 'options':
        return ipc.historySetOptions(action.quietSecs, action.syncOnOpenClose)
      case 'versionNow':
        return ipc.historyVersionNow()
      case 'connect':
        return ipc.historyConnect(action.url)
      case 'disconnect':
        return ipc.historyDisconnect()
      case 'sync':
        return ipc.historySync()
    }
  }

  async function historyAction(action: HistoryAction) {
    const vault = listing?.vault ?? null
    if (!vault || historyBusy) return
    historyBusy = true
    historyError = null
    try {
      const answer = await runHistory(action)
      if (listing?.vault === vault) historyState = answer
    } catch (error) {
      historyError = errorText(error)
      void readHistory()
    } finally {
      historyBusy = false
    }
  }

  async function openVersions() {
    if (!selected) return
    const rel = selected
    showVersions = true
    versionList = null
    versionsError = null
    const fresh = await call(() => ipc.readNote(rel))
    versionsCurrent = fresh?.text ?? note?.text ?? ''
    try {
      const list = await ipc.historyVersions(rel)
      if (selected === rel) versionList = list
    } catch (error) {
      versionsError = errorText(error)
      versionList = []
    }
  }

  async function versionText(version: ipc.Version): Promise<string | null> {
    try {
      return await ipc.historyVersionText(version.id, version.rel)
    } catch (error) {
      versionsError = errorText(error)
      return null
    }
  }

  /** Core saves what is on disk as a version first, then writes the old text through the ordinary save — so the
   *  restore can itself be undone, and the editor reloads exactly like after a "reload from disk". */
  async function restoreVersion(version: ipc.Version) {
    if (!selected || restoring || !canRestore(editorPhase)) return
    const rel = selected
    restoring = true
    versionsError = null
    try {
      await ipc.historyRestore(rel, version.id, version.rel)
      const fresh = await ipc.readNote(rel)
      if (selected === rel) {
        note = fresh
        external = { text: fresh.text, token: ++externalToken }
        keptRel = null
      }
      showVersions = false
      void readHistory()
    } catch (error) {
      versionsError = errorText(error)
    } finally {
      restoring = false
    }
  }

  /** The panel's two permission buttons. The same code path as the consent card's own button — one answer, one
   *  writer — so both places show np's receipt rather than a hope about what the click did. */
  async function setEmbeddings(granted: boolean) {
    // The same path as the card's buttons, including its in-flight guard.
    await answerConsent(granted)
  }

  /** A keystroke means a new question, and a new question starts from the remembered setting rather than from a
   *  one-off widening asked for against the last one. */
  function onQueryInput() {
    prefixOnce = false
    scheduleSearch()
  }

  /** The empty answer's offer: run *this* query again with word beginnings matched, once. It does not write the
   *  preference — that is what the toggle beside the box is for. */
  function widenThisSearch() {
    prefixOnce = true
    void runSearch()
  }

  function scheduleSearch() {
    clearTimeout(searchTimer)
    // 250 ms of quiet before asking np: each keystroke would otherwise start a search nobody finishes.
    searchTimer = setTimeout(() => void runSearch(), 250)
  }

  /** Where a dialog's new thing goes: the folder it was asked for, spelled as a `rel` prefix. */
  function prefixed(dialog: { folder?: string }, name: string): string {
    return `${dialog.folder ?? ''}${name}`
  }

  async function createFolder(rel: string) {
    const made = await call(() => ipc.createFolder(rel))
    if (made === null) return // the dialog stays up: a folder that was not made is not a thing to close on
    dialog = null
    await refresh()
  }

  async function moveEntry(from: string, to: string) {
    const planned = await ipc.previewRelink(from, to).catch(() => null)
    const moved = await call(() => ipc.moveEntry(from, to))
    if (moved === null) return
    dialog = null
    invalidateVaultImage(from)
    rememberMove(from, to)
    navStack = renameInNav(navStack, from, to)
    if (pinnedRef?.rel === from) pinnedRef = { ...pinnedRef, rel: to }
    await refresh()
    if (selected === from) {
      selected = to
      void refreshNoteLinks(to)
    }
    if (planned && planned.edits.length > 0) relinkPlan = planned
  }

  function moveIntoFolderFromTree(fromRel: string, destFolder: string) {
    const prefix = destFolder ? (destFolder.endsWith('/') ? destFolder : `${destFolder}/`) : ''
    const target = moveTo(fromRel, prefix)
    if (target !== fromRel) void moveEntry(fromRel, target)
  }

  /** Move this note into a folder, making the folder first when somebody named one that is not there yet.
   *
   *  The vault may have no folders at all — which is how the dialog read as "only an empty field" — and `create_folder`
   *  already makes parents, so a nested name needs nothing special. Half a plan is the failure to design for: if the
   *  folder could not be made, no move is sent and the dialog stays open with the name still in it. */
  async function createAndMove(rel: string, typed: string) {
    const plan = planMoveInto(rel, typed, moveTargets(rows, rel))
    if (plan.kind === 'refuse') {
      dialogSaid = plan.sentence
      return
    }
    const relink = await ipc.previewRelink(rel, plan.to).catch(() => null)
    let created: string | null = null
    if (plan.kind === 'create-then-move') {
      const made = await call(() => ipc.createFolder(plan.folder.replace(/\/$/, '')))
      if (made === null) return
      created = plan.folder
    }
    const moved = await call(() => ipc.moveEntry(rel, plan.to))
    if (moved === null) {
      if (created !== null) {
        dialogSaid = `Created ${created.replace(/\/$/, '')}, but the move was refused. The empty folder is still there.`
      }
      return
    }
    dialog = null
    dialogSaid = null
    invalidateVaultImage(rel)
    rememberMove(rel, plan.to)
    navStack = renameInNav(navStack, rel, plan.to)
    if (pinnedRef?.rel === rel) pinnedRef = { ...pinnedRef, rel: plan.to }
    await refresh()
    if (selected === rel) {
      selected = plan.to
      void refreshNoteLinks(plan.to)
    }
    if (relink && relink.edits.length > 0) relinkPlan = relink
  }

  /** Make the note the person asked for, under the name that will actually be a note. */
  /** The toolbar's two create buttons. `runAction` stays the row-menu path, which takes its target from the row the menu
   *  was opened on; this one takes it from the folder that is selected, because there is no row to ask. */
  function createInToolbar(kind: 'new' | 'folder') {
    // The row menu's path clears the menu inside `runAction`; this one is reached by button and by shortcut alike, and
    // a menu left open would float over the dialog it just opened.
    menu = null
    dialogSaid = null
    dialog = {
      kind,
      value: kind === 'new' ? suggestedName(destination.folder) : '',
      folder: destination.folder,
      blocked: createBlocked(listing !== null),
    }
  }

  /** What `+ note` offers in `folder` before anyone types: Enter takes it, typing replaces it (`suggestNoteName`). */
  function suggestedName(folder: string): string {
    return suggestNoteName((listing?.nodes ?? []).map((node) => node.rel), folder, localDay(), false)
  }

  async function createNote(typed: string, folder: string) {
    const plan = planNoteName(typed, folder)
    if (plan.rel === null) {
      // Refused in words, dialog up, name kept. Renaming it behind their back is how a note ends up called `untitled2`.
      dialogSaid = plan.said ?? 'That name will not work.'
      return
    }
    // Held in a local because narrowing does not follow a property into a closure: `() => ipc.createNote(plan.rel)`
    // would be asking for a `string | null`.
    const rel = plan.rel
    const created = await call(() => ipc.createNote(rel))
    if (created === null) return
    dialog = null
    if (plan.said !== null) notice = plan.said
    await refresh()
    // An empty `photo.png` opened in an editable buffer is an invitation to write prose into a file Jott's own walk
    // labels Image and note-processor never parses. The notice above already says what was made; there is nothing to
    // edit here.
    if (opensAsText(rel)) await openNote(rel)
  }

  async function renameEntry(to: string) {
    const from = selected
    if (!from) {
      dialog = null
      return
    }
    const planned = await ipc.previewRelink(from, to).catch(() => null)
    const outcome = await call(() => ipc.renameEntry(from, to))
    if (!outcome) return
    dialog = null
    invalidateVaultImage(from)
    notice = outcome.incomingLinks.length
      ? `renamed · ${outcome.incomingLinks.length} note${outcome.incomingLinks.length === 1 ? '' : 's'} still refer${outcome.incomingLinks.length === 1 ? 's' : ''} to the old name`
      : 'renamed'
    rememberMove(from, to)
    navStack = renameInNav(navStack, from, to)
    if (pinnedRef?.rel === from) pinnedRef = { ...pinnedRef, rel: to }
    selected = to
    await refresh()
    void refreshNoteLinks(to)
    if (planned && planned.edits.length > 0) relinkPlan = planned
  }

  async function deleteEntry(rel: string) {
    const said = await call(() => ipc.deleteEntry(rel))
    confirmDelete = null
    if (said) {
      notice = said
      invalidateVaultImage(rel)
      navStack = removeFromNav(navStack, rel)
      if (pinnedRef?.rel === rel) pinnedRef = null
      if (selected === rel) {
        selected = null
        note = null
        noteHeadings = []
        noteLinks = null
      }
      await refresh()
    }
  }

  async function answerConsent(granted: boolean) {
    // Two doors ask the same question — the status-line card and the settings panel — and a second press while np is
    // still answering would send a second `embeddings.enable` whose answer can arrive in either order. The guard
    // lives here, on the one path both doors share, rather than in either button's markup.
    if (consentBusy) return
    consentBusy = true
    try {
      await recordConsentAnswer(granted)
    } finally {
      consentBusy = false
    }
  }

  async function recordConsentAnswer(granted: boolean) {
    consent = null
    embeddingsOffer = null
    offerAskedFor = null
    // np's answer goes straight onto the card, and a stale refusal from before the button is cleared beside it: two
    // reports about one question, one of them ten minutes old, read as a window that disagrees with itself.
    const receipt = await call(() => ipc.setConsent(granted))
    if (receipt) {
      consentOutcome = receipt
      lastRefusal = null
    }
    void readConsentHelp()
    // "Allow the download" moves np's provider setting, which is half of what the dot reports. Asking again is how the
    // light agrees with the button that was just pressed, instead of waiting for a re-list nobody triggered.
    modelAskedFor = null
    void askModel()

    // A yes means *go*, not "yes, whenever the next save happens". This mattered more in 0.0.23 than before: with the
    // receipt card gone the strip is the only feedback a first download gets, and recording settings starts no
    // transfer — so the click produced np's `ok` and a screen that looked untouched. Walking the folder now is what
    // makes np begin fetching, which is what puts bytes on the bar. A decline starts nothing: there is nothing to fetch.
    if (granted && receipt) {
      await indexNow()
      // The walk has begun; np's marker exists or is about to. One more read, because the strip shows on a *moving*
      // count and the first reading of a fresh marker is enough to start drawing it.
      modelAskedFor = null
      await askModel()
    }
  }

  /** The same question, asked again later. "Stay keyword-only" answers the moment, not the year, and the way
      back should not be editing a TOML file — so the offer sits under the tree until it is taken up, and
      pressing it says exactly what it will do before it does it. */
  async function setUpEmbeddings() {
    // The model is downloaded from its button in Settings → Models, which is also where its size and progress are.
    offerDismissed = true
    await openSettings('models')
  }

  onMount(async () => {
    registry = await call(ipc.registryInfo)
    // §9: the window comes back to the folder it had. A vault that has gone missing is not an error worth
    // shouting about at startup — the empty state asks for a folder instead.
    const last = registry?.recent[0]
    if (last) {
      // A vault that has gone missing is not worth a shout at startup; the empty state asks instead.
      const reopened = await ipc.openVault(last).catch(() => null)
      if (reopened) adopt(reopened)
    } else {
      // Nothing to come back to, so nothing to ask about. Asking `list_vault` anyway used to be how a first run began:
      // core answers "no vault is open" — true, and not an error worth showing at all — and that sentence appeared in
      // the sidebar before anyone had done anything. The empty state asks for a folder; that is the message.
      listing = null
    }

    void ipc.onIngestEvent((event) => {
      if ('needsConsent' in event) consent = event.needsConsent
      if ('needsServerConsent' in event) serverAsk = event.needsServerConsent
      // Either answer can mean "embedding cannot run": np answers a configuration it dislikes with
      // `configuration-disabled`, and one it cannot parse or complete with a fault that arrives here as `refused`
      // (measured against 0.4.0 for a provider named without a model). Both are worth reading the settings over —
      // and `cardSentences` answers nothing when the settings are fine, so an unrelated refusal in a healthy folder
      // still raises no card.
      if ('refused' in event) {
        // Both facts stand: what np answered the button, and what it says now. `cardSentences` prints the receipt and
        // then this sentence — dropping the receipt put the paste-advice back over a file np had just written.
        lastRefusal = event.refused.message
        void readConsentHelp()
      }
      if ('disabled' in event) void readConsentHelp()
      if ('embedded' in event) {
        // Vectors were written, so whatever asked about a download has been answered one way or another.
        consent = null
        const rep = event.embedded
        if (rep.images_seen > 0) {
          if (rep.images_embedded > 0 && rep.images_refused === 0) {
            imageSummary = `${rep.images_embedded} ${rep.images_embedded === 1 ? 'image' : 'images'} embedded separately for meaning search.`
          } else if (rep.images_refused > 0) {
            imageSummary = `${rep.images_embedded > 0 ? `${rep.images_embedded} embedded; ` : ''}${rep.images_refused} ${rep.images_refused === 1 ? 'image' : 'images'} skipped during embedding (note text is embedded; images remain searchable by name and caption).`
          }
        }
        const fetched = event.embedded.fetched
        if (fetched) {
          modelReady = fetched
          lastRefusal = null
          void announceModelReady(fetched)
        } else {
          modelReady = null
        }
      }
      if ('indexed' in event) {
        todaySignal += 1
        if (selected !== null) void refreshNoteLinks(selected)
      }
      if ('working' in event && event.working.phase === 'fetching') {
        // np says bytes are arriving, which means its fetch marker exists — and that marker is what the strip reads.
        // Spending one cheap request on the reader connection here is the difference between a bar appearing within a
        // second of the first fetching line and waiting for some unrelated reason to re-ask.
        modelAskedFor = null
        void pollModel()
      }
      status = statusFor(event)
      // A finished pass changes every marker in the tree, and the tree is a snapshot of the stamps as they
      // were when it was listed. Without this re-list the status line says "completed" over dots that still
      // say "waiting for the index" — which is exactly what a tester reported and reasonably called confusing.
      if ('indexed' in event || 'embedded' in event || 'refused' in event || 'disabled' in event) {
        // The dot reads np's `models.list`, and a pass is exactly what changes what sits in that directory. Asking
        // again is one cheap request; the alternative is a light that stays amber through a finished download.
        modelAskedFor = null
        scheduleRelist()
      }
    })
    // Bounded: a long run produces thousands of rows, and core's ring holds two hundred anyway. The drawer shows
    // the newest ones, so dropping the oldest loses nothing that was still on screen.
    void ipc.onTraceRow((row) => {
      traceRows = [...traceRows.slice(-399), row]
    })

    void ipc.onVaultChanged((change) => void onVaultChanged(change.rel))
    void ipc.onNpMissing((payload) => (npMissing = payload))
    // Heard here rather than in the chat panel, which may be closed while a turn still writes.
    void ipc.onChatEvent((event) => {
      if (event.type === 'changed') void onChatChanged(event.text)
    })
  })

</script>

<svelte:window
  onkeydown={(event) => void onWindowKey(event)}
  onclick={() => (menu = null)}
/>

<main
  class="window"
  class:dragging={draggingSide || draggingChat}
  class:no-side={sidebarHidden}
  style="--side: {sidePx}px; --chat: {chatOpen ? chatPx : 0}px"
>
  {#if !sidebarHidden}
    <Sidebar
      {vaultName}
      vaultPath={listing?.vault ?? null}
      {recents}
      {rows}
      open={openFolders}
      selected={showToday ? null : selected}
      {selectedFolder}
      destinationLabel={destination.label}
      item={statusItem({
        vaultOpen: listing !== null,
        npMissing: npMissing !== null,
        status,
        awaitingIndex,
        needs: need?.word ?? null,
      })}
      {status}
      todayActive={showToday}
      ontoday={listing !== null ? openTodayView : null}
      sortOrder={treeSort}
      onsortchange={setTreeSort}
      onmoveinto={moveIntoFolderFromTree}
      {archivedCount}
      showArchived={showArchivedOriginals}
      ontogglearchived={() => (showArchivedOriginals = !showArchivedOriginals)}
      bind:treeHost
      bind:vaultMenu={vaultMenuOpen}
      ontoggle={toggleFolder}
      onselect={(rel) => void openNote(rel)}
      onselectfolder={(rel) => (selectedFolder = rel)}
      onmenu={openMenu}
      onnewnote={() => createInToolbar('new')}
      onnewfolder={() => createInToolbar('folder')}
      onsearch={() => openPalette()}
      onopenfolder={() => void pickFolder()}
      onrecent={(path) => void openRecent(path)}
      onsettings={() => void openSettings()}
      onabout={() => void openAbout()}
      onstatus={() => (statusOpen = !statusOpen)}
      onhide={toggleSidebar}
    />

    <!-- The width of the list is yours: drag this strip, nudge it with the arrow keys (Shift for a bigger step), or
         double-click / Home for the default. `role="separator"` with a value is the ARIA pattern for a split bar, which
         Svelte's interactive-role list does not know — hence the two silenced warnings. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="splitter"
      role="separator"
      aria-orientation="vertical"
      tabindex="0"
      aria-label="Sidebar width"
      aria-valuemin={SIDE_MIN}
      aria-valuemax={sideMax(viewport.w)}
      aria-valuenow={sidePx}
      title="Drag to resize the list · double-click or Home for the default width"
      data-testid="sidebar-splitter"
      onpointerdown={startSideDrag}
      onpointermove={moveSideDrag}
      onpointerup={endSideDrag}
      onpointercancel={endSideDrag}
      ondblclick={resetSide}
      onkeydown={nudgeSide}
    ></div>
  {/if}

  {#if menu !== null}
    <!-- A real menu, on the row that was clicked, offering only what `actionsFor` says can be done to it. -->
    <div class="row-menu card" style:left="{menu.x}px" style:top="{menu.y}px" role="menu" tabindex="-1">
      {#each actionsFor(menu.rel === null ? null : rows.find((row) => row.rel === menu?.rel) ?? null) as action (action)}
        <button type="button" role="menuitem" onclick={() => runAction(action, menu?.rel ?? null)}>
          {actionLabel(action)}
        </button>
      {:else}
        <span class="quiet">Nothing to do here.</span>
      {/each}
    </div>
  {/if}

  <section class="middle">
    {#if status?.tone === 'busy' && sidebarHidden}
      <!-- With the sidebar hidden, the edge of the page is where work in progress shows. -->
      <div class="edge" aria-hidden="true"></div>
    {/if}
    <TopBar
      rel={showToday ? null : selected}
      readonly={(note?.readonly ?? false) || selectedIsGenerated}
      saveWord={saveWord(editorPhase)}
      savePhase={editorPhase}
      versionsOn={historyState?.enabled ?? false}
      {sidebarHidden}
      onshowsidebar={toggleSidebar}
      onversions={() => void openVersions()}
      onrename={() => runAction('rename', selected)}
      onmove={() => runAction('move', selected)}
      ontrash={() => runAction('delete', selected)}
      onclose={closeNote}
      {chatOpen}
      onchat={() => setChatOpen(!chatOpen)}
      stamp={!showToday && selectedRow && selectedRow.kind === 'Note' ? { tone: selectedRow.tone, title: selectedRow.title } : null}
      onokf={!showToday && selected !== null && !selectedIsGenerated && !(note?.readonly ?? false) ? () => (okfFor = selected) : null}
      onmakeokf={!showToday && selected !== null && !selectedIsGenerated && !(note?.readonly ?? false) ? () => (makingOkf = true) : null}
      onokfcluster={listing !== null ? () => (okfClusterOpen = true) : null}
      onokfimport={listing !== null ? () => (okfImportOpen = true) : null}
      onokfbundle={listing !== null ? () => (okfBundleOpen = true) : null}
      mode={showToday ? null : editorSettings.mode}
      onmode={(mode) => setEditorSettings({ mode })}
      canBack={canGoBack(navStack)}
      canForward={canGoForward(navStack)}
      onback={() => void navigateHistory(-1)}
      onforward={() => void navigateHistory(1)}
      headings={showToday ? [] : noteHeadings}
      onjumpheading={(line) => editorRef?.jumpToLine(line)}
      pinnedActive={selected !== null && pinnedRef?.kind === 'Note' && pinnedRef.rel === selected}
      onpin={!showToday && selected !== null ? () => togglePinNote(selected!) : null}
      onfind={!showToday && selected !== null ? () => editorRef?.openFind() : null}
      onreveal={selected !== null ? () => void revealEntry(selected) : null}
      bind:menuOpen={noteMenuOpen}
      bind:okfOpen={okfMenuOpen}
      bind:outlineOpen={outlineMenuOpen}
    />

    <div class="workspace-body" class:has-pinned={pinnedRef !== null}>
      <div class="primary-pane">
        {#if showToday && listing !== null}
          <Today
            vault={listing.vault}
            refreshSignal={todaySignal}
            onopen={(rel) => void openNote(rel)}
            onchanged={() => void refresh()}
            onfinishday={finishDayWithAi}
          />
        {:else if selected === null}
          <EmptyState
            vaultOpen={listing !== null}
            recent={recentShown}
            {npMissing}
            onopen={(rel) => void openNote(rel)}
            onopenfolder={() => void pickFolder()}
            ontoday={listing !== null ? openTodayView : null}
          />
        {:else}
          <Editor
            bind:this={editorRef}
            bind:findOpen
            saveSignal={saveSignal}
            highlight={hitQuery}
            highlightPrefix={prefixOn}
            readonly={note?.readonly ?? false}
            notes={listing?.nodes ?? []}
            openFolder={() => void pickFolder()}
            rel={selected}
            {note}
            {external}
            kept={keptRel === selected}
            onphase={reportPhase}
            onsave={saveThroughCommand}
            onmirror={(rel, text) => {
              if (!bufferStillInPlace()) return
              void ipc.mirrorBuffer(rel, text)
            }}
            onusemirror={useMirror}
            ondiscardmirror={discardMirror}
            onreload={() => {
              if (!selected) return
              const rel = selected
              void (async () => {
                const fresh = await call(() => ipc.readNote(rel))
                if (!fresh) return
                note = fresh
                external = { text: fresh.text, token: ++externalToken }
                keptRel = null
              })()
            }}
            onkeep={() => (keptRel = selected)}
            mode={editorSettings.mode}
            toolbar={editorSettings.toolbar}
            lineNumbersOn={editorSettings.lineNumbers}
            split={editorSettings.split}
            onsplit={(share) => setEditorSettings({ split: share })}
            {makingOkf}
            onmakingdone={() => (makingOkf = false)}
            {reviewer}
            onreviewer={setReviewer}
            onopenlink={openLink}
            onerror={(message) => (notice = message)}
            links={noteLinks}
            onopenbacklink={(src, hl) => void openNote(src, hl ?? '')}
            onimageadded={() => void refresh()}
            onheadings={(list) => (noteHeadings = list)}
          />
        {/if}
      </div>

      {#if pinnedRef !== null}
        <PinnedPane
          rel={pinnedRef.rel}
          kind={pinnedRef.kind}
          linkedNotes={pinnedRef.linkedNotes}
          nodes={listing?.nodes ?? []}
          canInsert={!showToday && selected !== null && !selectedIsGenerated && !(note?.readonly ?? false)}
          onopen={(rel) => void openNote(rel)}
          onopenlink={openLink}
          oninsertimage={(imgRel) => editorRef?.insertVaultImage(imgRel)}
          onreveal={(rel) => void revealEntry(rel)}
          onclose={() => (pinnedRef = null)}
        />
      {/if}
    </div>
  </section>

  <!-- The drawer spans every column in the last row, under everything that reads and writes. -->
  {#if showDiagnostics}
    <Diagnostics
      snapshot={snapshot}
      live={traceRows}
      jottVersion={about?.jottVersion ?? 'unknown'}
      onClose={() => (showDiagnostics = false)}
    />
  {/if}

  <StatusPopover
    open={statusOpen && !sidebarHidden}
    {status}
    mode={searchMode}
    model={modelFacts}
    {awaitingIndex}
    {awaitingEmbed}
    {formatsNotice}
    {npMissing}
    vaultOpen={listing !== null}
    {need}
    onneed={answerNeed}
    {imageSummary}
    unresolvedCount={noteLinks?.unresolved.length ?? 0}
    onindex={() => {
      statusOpen = false
      void indexNow()
    }}
    onsettings={() => void openSettings('search')}
    onclose={() => (statusOpen = false)}
  />

  <!-- The corner: questions stay until answered, news goes by itself (`toasts.ts`). Nothing here moves the page. -->
  <div class="toasts" aria-live="polite">
    {#if problem}
      <Toast kind="problem" testid="global-problem" tone="warn" ondismiss={() => (problem = null)}>
        <p class="warn">{problem}</p>
      </Toast>
    {/if}
    {#if npMissing && listing !== null}
      <Toast kind="problem" testid="np-missing" tone="warn">
        <p class="np">{npMissing.message} <span class="hint">{npMissing.installHint}</span></p>
      </Toast>
    {/if}
    {#if downloadShown}
      <Toast kind="download" testid="download-banner">
        <p><b class="words">{downloadSentence(downloadShown)}</b></p>
        {#if downloadShown.bytesTotal !== null}
          <progress data-testid="download-bar" value={downloadShown.bytesDone} max={downloadShown.bytesTotal}></progress>
        {:else}
          <!-- np did not announce a size, so nothing pretends to know one: a moving stripe says bytes are arriving. -->
          <span class="stripe" role="progressbar" aria-label="downloading the model"></span>
        {/if}
      </Toast>
    {/if}
    {#if rerankDownloadShown}
      <Toast kind="rerank-download" testid="rerank-download">
        <p><b class="words">{rerankDownloadShown.line}</b></p>
        {#if rerankDownloadShown.done !== null && rerankDownloadShown.total !== null}
          <progress value={rerankDownloadShown.done} max={rerankDownloadShown.total}></progress>
        {:else}
          <span class="stripe" role="progressbar" aria-label="downloading the ranking model"></span>
        {/if}
      </Toast>
    {/if}
    {#if modelReady}
      <Toast kind="model-ready" testid="model-ready" ondismiss={() => (modelReady = null)}>
        <p>{modelReadySentence(modelReady)}</p>
        <span class="buttons"><button type="button" onclick={() => (modelReady = null)}>Dismiss</button></span>
      </Toast>
    {:else if cardLines.length > 0 && listing}
      <!-- Consent was answered and note-processor still cannot embed: what Jott recorded, and the one decision left. -->
      <Toast kind="consent" testid="consent-card" tone="warn">
        <div class="card-lines">
          {#each cardLines as line (line)}
            <p>{line}</p>
          {/each}
        </div>
        <span class="buttons">
          {#if cardUsesServer}
            <button type="button" class="primary" data-testid="consent-use-server" disabled={serverAllowing} onclick={() => void useServerHere()}>
              Use it for this folder
            </button>
            <button type="button" data-testid="consent-endpoints" onclick={() => void openSettings('endpoints')}>Open Endpoints</button>
          {:else if cardCanAllow}
            <button type="button" class="primary" data-testid="consent-allow" onclick={() => void openSettings('models')}>
              Open Settings → Models
            </button>
          {:else if consentHelp?.gap === 'configUnreadable'}
            <button type="button" data-testid="consent-retry" onclick={() => void retryEmbeddings()}>Try again</button>
          {/if}
        </span>
      </Toast>
    {:else if listing && awaitingEmbed > 0 && !consent && embeddingsOffer && !offerDismissed && !modelsIntroShown && !embedding?.enabled}
      <Toast kind="consent" testid="embeddings-offer" ondismiss={() => (offerDismissed = true)}>
        <p>
          {awaitingEmbed === 1 ? '1 note is' : `${awaitingEmbed} notes are`} indexed but not embedded, so search finds their
          words and not their meanings.
        </p>
        <span class="buttons"><button type="button" onclick={() => void setUpEmbeddings()}>Set up embeddings</button></span>
      </Toast>
    {/if}
    {#if status?.action === 'consent' && consent && embedServer?.ready && !embedServer.inUse && !cardUsesServer}
      <!-- The queue asked about the local model, but a server is already set up: that is the answer to offer. -->
      <Toast kind="consent" testid="consent-question">
        <p>{serverOffer({ ready: true, inUse: false, host: embedServer.host, place: embedServer.place, model: embedServer.settings.model })}</p>
        <span class="buttons">
          <button type="button" class="primary" data-testid="consent-use-server" disabled={serverAllowing} onclick={() => void useServerHere()}>
            Use it for this folder
          </button>
          <button type="button" onclick={() => void answerConsent(false)}>Stay keyword-only</button>
        </span>
      </Toast>
    {:else if status?.action === 'consent' && consent && !embedServer?.inUse}
      <Toast kind="consent" testid="consent-question">
        <p>{status.text}</p>
        <span class="buttons">
          <button type="button" class="primary" data-testid="consent-to-models" onclick={() => void openSettings('models')}>
            Open Settings → Models
          </button>
          <button type="button" onclick={() => void answerConsent(false)}>Stay keyword-only</button>
        </span>
      </Toast>
    {/if}
    {#if serverAsk && vaultName}
      <Toast kind="consent" testid="server-consent">
        <p data-testid="server-consent-text">{serverConsentSentence(vaultName, serverAsk.host, serverAsk.place)}</p>
        <span class="buttons">
          {#if serverAsk.host}
            <button type="button" class="primary" data-testid="server-consent-allow" disabled={serverAllowing} onclick={() => void allowServer()}>
              Allow for this folder
            </button>
          {:else}
            <button type="button" class="primary" data-testid="server-consent-settings" onclick={() => { serverAsk = null; void openSettings('models') }}>
              Open Settings → Models
            </button>
          {/if}
          <button type="button" data-testid="server-consent-dismiss" onclick={() => (serverAsk = null)}>Not now</button>
        </span>
      </Toast>
    {/if}
    {#if modelsIntroShown}
      <Toast kind="models-intro" testid="models-intro">
        <p>
          <b>Search works better with models.</b> The embedding model lets search find notes by what they mean, not only by
          their words, and is highly recommended. The ranking model puts the best matches first and is optional. Both run on
          this computer, and nothing downloads until you choose.
        </p>
        <span class="buttons">
          <button type="button" class="primary" data-testid="models-intro-open" onclick={() => { dismissModelsIntro(); void openSettings('models') }}>
            Open Settings → Models
          </button>
          <button type="button" data-testid="models-intro-dismiss" onclick={dismissModelsIntro}>Not now</button>
        </span>
      </Toast>
    {/if}
    {#if historyHintShown}
      <Toast kind="history-hint" testid="history-hint">
        <p>
          {historyState?.git.found
            ? 'Jott can keep versions of your notes and bring back an earlier one.'
            : 'Jott can keep versions of your notes, restore earlier ones and back them up — once git is installed.'}
        </p>
        <span class="buttons">
          <button type="button" data-testid="history-hint-open" onclick={() => { dismissHistoryHint(); void openSettings('versions') }}>Show me</button>
          <button type="button" data-testid="history-hint-dismiss" onclick={dismissHistoryHint}>Not now</button>
        </span>
      </Toast>
    {/if}
    {#if notice}
      <Toast kind="notice" testid="notice" ondismiss={() => (notice = null)}>
        <p class="note-said">{notice}</p>
      </Toast>
    {/if}
    {#each (listing?.warnings ?? []).filter((warning) => !dismissedWarnings.has(warning)) as warning (warning)}
      <!-- Sentences from the backend, shown as written (§4). -->
      <Toast kind="warning" tone="warn" ondismiss={() => (dismissedWarnings = new Set([...dismissedWarnings, warning]))}>
        <p class="warn">{warning}</p>
      </Toast>
    {/each}
  </div>

  <Prompt
    bind:dialog
    trash={confirmDelete}
    said={dialogSaid}
    folders={dialog?.kind === 'move' ? moveTargets(rows, dialog.rel ?? '') : []}
    onsubmit={submitDialog}
    oncancel={cancelDialog}
    onpickfolder={() => void pickFolder()}
    oncreateandmove={() => dialog?.rel && void createAndMove(dialog.rel, dialog.newFolder ?? '')}
    ontrash={(rel) => void deleteEntry(rel)}
  />

  {#if relinkPlan !== null}
    <RelinkDialog
      plan={relinkPlan}
      busy={relinkBusy}
      onapply={applyRelinkEdits}
      onclose={() => (relinkPlan = null)}
    />
  {/if}

  {#if paletteOpen}
    <Palette
      bind:query={searchQuery}
      nodes={listing?.nodes ?? []}
      {commands}
      {results}
      {searching}
      {prefixOn}
      {prefixOnce}
      {searchMode}
      {awaitingIndex}
      {rerankOn}
      {reranking}
      {rerankedResults}
      {retrievalResults}
      {ownOrder}
      imageCatalog={vaultExtras.images}
      tagCatalog={vaultExtras.tags}
      oninput={onQueryInput}
      onopen={(rel, fromQuery) => void openNote(rel, fromQuery)}
      onopenimage={(rel, linked) => openImageViewer(rel, linked)}
      onpin={(rel) => togglePinNote(rel)}
      onrun={runCommand}
      onwiden={widenThisSearch}
      ontoggleorder={toggleOwnOrder}
      onclose={() => (paletteOpen = false)}
    />
  {/if}

  {#if showSettings}
    <Settings
      mode={searchMode}
      prefix={prefixOn}
      rerank={rerankOn}
      editor={editorSettings}
      oneditor={setEditorSettings}
      {reviewer}
      onreviewer={setReviewer}
      {reranker}
      {rerankerInstalling}
      {embedding}
      ondownload={(which) => void downloadModel(which)}
      oncancel={(which) => void cancelModel(which)}
      vectors={results?.vectors ?? null}
      cardFacts={cardFacts}
      embeddingsLoading={embeddingsLoading}
      consentBusy={consentBusy}
      onmode={chooseMode}
      onprefix={choosePrefix}
      onrerank={chooseRerank}
      onrerankinstall={() => void installRerankerFile()}
      ontopn={(n) => void chooseTopN(n)}
      onconsent={(granted) => void setEmbeddings(granted)}
      history={historyState}
      vaultOpen={listing !== null}
      historyBusy={historyBusy}
      historyError={historyError}
      onhistory={(action) => void historyAction(action)}
      {about}
      {aboutLoading}
      onDiagnostics={() => void openDiagnostics()}
      section={settingsSection}
      folderName={vaultName}
      onendpointschanged={() => void afterEndpointsChanged()}
      onClose={() => (showSettings = false)}
    />
  {/if}

  {#if okfFor !== null}
    <OkfDialog
      rel={okfFor}
      files={(listing?.nodes ?? []).filter((n) => n.kind !== 'Folder').map((n) => n.rel)}
      loadText={() => okfText(okfFor ?? '')}
      onapply={(text, reviewed) => applyOkf(okfFor ?? '', text, reviewed)}
      oncopy={(text, reviewed) => copyOkf(okfFor ?? '', text, reviewed)}
      onfiled={(outcome, reviewed) => filedOkf(okfFor ?? '', outcome, reviewed)}
      onendpoints={() => {
        okfFor = null
        void openSettings('endpoints')
      }}
      onclose={() => (okfFor = null)}
    />
  {/if}

  {#if okfClusterOpen}
    <OkfClusterDialog
      current={selected}
      onendpoints={() => {
        okfClusterOpen = false
        void openSettings('endpoints')
      }}
      onwritten={clusteredOkf}
      onclose={() => (okfClusterOpen = false)}
    />
  {/if}

  {#if okfBundleOpen}
    <OkfBundleDialog
      folders={(listing?.nodes ?? []).filter((n) => n.kind === 'Folder').map((n) => n.rel)}
      current={selected}
      onopen={(rel) => {
        okfBundleOpen = false
        void openNote(rel)
      }}
      onchanged={() => void refresh()}
      onclose={() => (okfBundleOpen = false)}
    />
  {/if}

  {#if okfImportOpen}
    <OkfImportDialog
      current={selected}
      onbundle={() => {
        okfImportOpen = false
        okfBundleOpen = true
      }}
      onendpoints={() => {
        okfImportOpen = false
        void openSettings('endpoints')
      }}
      onwritten={async (written) => {
        await refresh()
        notice = `Imported ${written.concepts.length} concept${written.concepts.length === 1 ? '' : 's'} as unverified OKF.`
        if (written.concepts[0]) await openNote(written.concepts[0])
      }}
      onclose={() => (okfImportOpen = false)}
    />
  {/if}

  {#if showVersions && selected !== null}
    <VersionsPanel
      rel={selected}
      versions={versionList}
      current={versionsCurrent}
      restorable={canRestore(editorPhase)}
      busy={restoring}
      error={versionsError}
      loadText={versionText}
      onrestore={(version) => void restoreVersion(version)}
      onClose={() => (showVersions = false)}
    />
  {/if}
  {#if chatOpen}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="chat-splitter"
      role="separator"
      aria-orientation="vertical"
      aria-label="Chat width"
      tabindex="-1"
      title="Drag to resize the chat"
      data-testid="chat-splitter"
      onpointerdown={startChatDrag}
      onpointermove={moveChatDrag}
      onpointerup={endChatDrag}
      onpointercancel={endChatDrag}
    ></div>
    <ChatPanel
      bind:this={chatPanel}
      folderName={listing ? basename(listing.vault) : null}
      notes={notePaths}
      mode={searchMode}
      onopennote={(rel) => void openNote(rel)}
      onsettings={() => void openSettings('endpoints')}
      onclose={() => setChatOpen(false)}
      onleave={() => (document.querySelector('.cm-content') as HTMLElement | null)?.focus()}
    />
  {/if}

</main>

<style>
  .window {
    display: grid;
    /* Sidebar, the handle over its border, the page. The handle is a real element, so it has a track of its own. */
    grid-template-columns: var(--side, 248px) 0 1fr 0 var(--chat, 0px);
    /* Row 1 reads and writes; row 2 is the diagnostics drawer, spanning every column when it is open. */
    grid-template-rows: 1fr auto;
    height: 100vh;
  }
  .window.no-side {
    grid-template-columns: 0 0 1fr 0 var(--chat, 0px);
  }
  .window > :global(.chat) {
    grid-column: 5;
    grid-row: 1;
  }
  .chat-splitter {
    grid-column: 4;
    grid-row: 1;
    width: 6px;
    margin-inline-start: -3px;
    z-index: 6;
    cursor: ew-resize;
    touch-action: none;
  }
  .chat-splitter:hover {
    background: var(--accent-soft);
  }
  .window > :global(.side) {
    grid-column: 1;
    grid-row: 1;
  }
  /* The handle sits over the sidebar's border rather than being one, and is wider than the line so a pointer can find
     it. `touch-action: none` keeps a finger drag from being taken as a pan of the page. */
  .splitter {
    grid-column: 2;
    grid-row: 1;
    width: 6px;
    margin-inline-start: -3px;
    z-index: 6;
    background: transparent;
    cursor: ew-resize;
    touch-action: none;
  }
  .splitter:hover,
  .splitter:focus-visible {
    background: var(--accent-soft);
  }
  .window.dragging {
    user-select: none;
    cursor: ew-resize;
  }
  @media (forced-colors: active) {
    .splitter {
      border: 1px solid;
      border-color: CanvasText;
      background: Canvas;
    }
  }
  .middle {
    position: relative;
    grid-column: 3;
    grid-row: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    background: var(--paper);
  }
  .middle > :global(.editor) {
    flex: 1;
    min-height: 0;
  }
  .workspace-body {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }
  .workspace-body.has-pinned {
    grid-template-columns: minmax(0, 1fr) minmax(260px, 38%);
  }
  .primary-pane {
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .primary-pane > :global(.editor) {
    flex: 1;
    min-height: 0;
  }
  .edge {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 2px;
    z-index: 3;
    background: repeating-linear-gradient(90deg, var(--accent) 0 25%, transparent 25% 50%) 0 0 / 200% 100%;
    animation: slide 1.4s linear infinite;
  }
  .toasts {
    position: fixed;
    /* Left of the chat when it is open, so a notification never sits over its input. */
    right: calc(var(--chat, 0px) + 16px);
    bottom: 16px;
    z-index: 35;
    display: flex;
    flex-direction: column-reverse;
    gap: 8px;
    pointer-events: none;
  }
  .stripe {
    display: block;
    height: 4px;
    border-radius: 2px;
    background: repeating-linear-gradient(90deg, var(--accent) 0 25%, transparent 25% 50%) 0 0 / 200% 100%;
    animation: slide 1.4s linear infinite;
  }
  @keyframes slide {
    to {
      background-position: -200% 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .stripe,
    .edge {
      animation: none;
    }
  }
  .card-lines {
    display: grid;
    gap: 4px;
  }
  .warn,
  .np {
    color: #b8863b;
  }
  .hint {
    display: block;
    color: var(--muted);
  }
  @media (prefers-color-scheme: dark) {
    .warn,
    .np {
      color: #d9a441;
    }
  }
  .row-menu {
    position: fixed;
    z-index: 40;
    display: flex;
    flex-direction: column;
    min-width: 11rem;
    padding: 4px;
    font-size: 13px;
  }
  .row-menu button {
    border: 0;
    background: none;
    color: inherit;
    text-align: start;
    padding: 6px 10px;
    border-radius: 6px;
  }
  .row-menu button:hover {
    background: var(--hover);
  }
  .row-menu .quiet {
    padding: 6px 10px;
    opacity: 0.6;
  }
</style>
