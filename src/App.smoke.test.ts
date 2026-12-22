// @vitest-environment jsdom
// jsdom has no layout engine: a `Range` there cannot answer `getClientRects`, and CodeMirror measures its text in an
// animation frame — often after the test that mounted the editor has already finished, so the throw arrives as an
// unhandled error and fails a suite whose tests all passed. These tests are about which words the window shows, not
// about pixel geometry, so the measurement gets the honest jsdom answer: nothing is on screen yet.
declare global {
  interface Range {
    getClientRects(): DOMRectList
    getBoundingClientRect(): DOMRect
  }
}
const emptyRect = { x: 0, y: 0, width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0 } as DOMRect
Range.prototype.getClientRects = () => Object.assign([], { length: 0, item: () => null }) as unknown as DOMRectList
Range.prototype.getBoundingClientRect = () => emptyRect
/**
 * The window rendering *something* is the one thing no test checked until a colleague installed 0.0.3 and
 * reported a white screen. Everything else here is logic; this is the mount itself: `main.ts` runs, Svelte
 * builds a tree, and the drawn shape from `index.html` gets out of the way.
 *
 * It is deliberately shallow. A jsdom mount cannot tell me whether CodeMirror laid out a line or whether a
 * colour is legible — it tells me whether the app got as far as having a DOM at all, which is what a white
 * window means when it isn't a missing file.
 */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { EditorView } from '@codemirror/view'
import { unmount, type Component } from 'svelte'
import { MODE_KEY, PREFIX_KEY } from './lib/searchSettings'
import { DRAWER_KEY, SIDE_KEY } from './lib/layoutSize'
import type { IngestEvent } from './lib/ipc'

/** Which backend this window believes it is talking to. */
type Scene = 'empty' | 'vault' | 'indexed' | 'needs-embedding' | 'folders'
const scenario = vi.hoisted(() => ({ current: 'empty' as unknown as Scene }))
/** What the native confirm dialog answers. Tests set it before pressing a button that asks. */
const confirmed = vi.hoisted(() => ({ current: false }))
const commands = vi.hoisted(() => [] as string[])
/** Every argument set the window sent to `search_vault`, so a test can see what actually crossed the wire. */
const searchCalls = vi.hoisted(() => [] as Record<string, unknown>[])
/** The start page's side of the wire: what `list_items` answers, and every tick the window sent. */
const todayStub = vi.hoisted(() => ({ items: [] as Record<string, unknown>[], ticks: [] as Record<string, unknown>[], refuse: false }))
/** Two hits for `kaffee`, which the ranking model (np 0.7.0) swaps when the window asks it to — the one query in this
    stub with enough results for the second step to run. */
const rerankStub = vi.hoisted(() => ({ on: false }))
/** Settings → Models' embedding row. A download lands at once here, so a test can follow the press through to np being
    asked to switch embeddings on. */
const embeddingStub = vi.hoisted(() => ({
  fresh: () => ({
    modelId: 'embeddinggemma-2',
    present: false as boolean | null,
    bytesTotal: 309_855_456,
    downloading: null,
    busy: null as string | null,
    error: null as string | null,
    enabled: false,
    external: false,
  }),
  status: null as null | Record<string, unknown>,
  downloads: 0,
}))
/** The backend version every stub reports. One place, because the About assertions below check that this exact
    string travels from `app_info` through the panel to the screen — a second copy of it would pass either way. */
// The build this release ships with (§12). An older number here once hid a test that only passed against a backend
// Jott no longer accepts.
const NP_STUB_VERSION = '0.5.1'

/** Set by one test to say what np claims about the folder: `false` = never scanned, `true` = indexed and searched.
    The fixture's tree markers deliberately disagree with both, so whichever way the window resolves it is a choice. */
const searchSays: { indexed: boolean | null } = { indexed: null }

/** When on, `search_vault` answers the way np 0.5.1 does with word-beginning matching: the row was reached from
 *  `grand`, and np says so in `prefix_used`, `prefix_terms` and `matched_exactly`. */
const widening = vi.hoisted(() => ({ on: false }))
/** A pending `models.list`, for the folder-switch race. Only the *first* answer is delayed: delay them all and both
    arrive late by the same amount, so the one that was asked first is still the one that lands first and the race the
    test claims to run never happens. */
const slowStatus = vi.hoisted(() => ({ on: false, served: 0 }))
/** The two "nobody could say" facts, set per test: an unreadable settings file, and np's own sentence for a models
    directory it could not list. */
const statusExtras = vi.hoisted(() => ({
  current: { configUnreadable: false, modelsDirError: null as string | null },
}))
// What note-processor's `models.list` says about the model, per test: here / not here / never answered.
/** `embeddings_status` refuses while this is on: the reader timing out behind a search (issue #33). */
const statusFails = vi.hoisted(() => ({ on: false }))
/** Fields laid over the ranking model's status, for the download-strip test. */
const rerankerOver = vi.hoisted(() => ({ current: {} as Record<string, unknown> }))
const modelStatus = vi.hoisted(() => ({
  current: {
    provider: null,
    modelId: null,
    present: null,
    bytesTotal: null,
    downloading: null,
  } as {
    provider: string | null
    modelId: string | null
    present: boolean | null
    bytesTotal: number | null
    downloading?: { modelId: string; bytesDone: number; bytesTotal: number | null } | null
  },
}))

/** A stand-in for `matchMedia`, which jsdom does not have: the window asks which colour scheme the desktop is in,
 *  and CodeMirror has to be told the answer (0.0.15 never told it, so CM painted a black caret on dark paper). */
const media = vi.hoisted(() => {
  const listeners = new Set<(event: { matches: boolean }) => void>()
  return {
    matches: false,
    addEventListener: (_: string, fn: (event: { matches: boolean }) => void) => void listeners.add(fn),
    removeEventListener: (_: string, fn: (event: { matches: boolean }) => void) => void listeners.delete(fn),
    /** Start over: no leftover listeners from a window this test already destroyed. */
    reset(matches = false) {
      listeners.clear()
      this.matches = matches
    },
    /** Flip the scheme the way the OS would, with the window open. */
    set(next: boolean) {
      this.matches = next
      for (const fn of [...listeners]) fn({ matches: next })
    },
  }
})

/** Every `create_folder` / `move_entry` the window sent, with its arguments, in order. */
const moveCalls = vi.hoisted(() => ({ current: [] as Record<string, unknown>[] }))
/** Make `create_folder` refuse, to check what the dialog does when half a plan fails. */
const moveSays = vi.hoisted(() => ({ createFails: false, moveFails: false }))
/** What the desktop folder picker answers. `null` is a cancelled dialog; a path is a chosen folder. */
const picked = vi.hoisted(() => ({ current: null as string | null }))
/** The listing each scene answers with, whichever command asks for it. Opening a folder and re-listing it must not be
 *  able to disagree about what is inside — and `list_vault` with no session open is a refusal, not an empty listing. */
/** Notes a test adds to whatever its scene lists, for the cases that need more than one note to point at. */
const extraNodes = vi.hoisted(() => ({ list: [] as { rel: string; kind: string; size: number; mtimeMs: number | null; state: string | null }[] }))
const listingFor = vi.hoisted(() => (scene: string, path?: string) => {
  const base = {
    vault: path || 'C:\\notes',
    nodes: [
      { rel: 'inbox.md', kind: 'Note', size: 12, mtimeMs: 1_700_000_000_000, state: 'Waiting' },
      { rel: 'INDEX.md', kind: 'Generated', size: 900, mtimeMs: null, state: null },
    ],
    warnings: ['One folder could not be read.'],
  }
  type StubNode = { rel: string; kind: string; size: number; mtimeMs: number | null; state: string | null }
  let nodes: StubNode[] = [...base.nodes, ...extraNodes.list]
  if (scene === 'folders') {
    // One folder with something in it, one that was just made and has nothing, and two files that are not notes. The
    // difference between the folders is the whole of item B: a brand-new one used to be bold text and nothing else.
    nodes = [
      { rel: 'notes', kind: 'Folder', size: 0, mtimeMs: 1_700_000_000_000, state: null },
      { rel: 'notes/a.md', kind: 'Note', size: 9, mtimeMs: 1_700_000_000_000, state: 'Indexed' },
      { rel: 'ideas', kind: 'Folder', size: 0, mtimeMs: 1_700_000_000_000, state: null },
      // One of each kind the walk knows that is not a note, for the sentence about what note-processor reads.
      { rel: 'scan.pdf', kind: 'Attachment', size: 4096, mtimeMs: 1_700_000_000_000, state: null },
      { rel: 'photo.png', kind: 'Image', size: 2048, mtimeMs: 1_700_000_000_000, state: null },
    ]
  } else if (scene === 'needs-embedding') {
    nodes = [{ rel: 'inbox.md', kind: 'Note', size: 12, mtimeMs: 1_700_000_000_000, state: 'Indexed' }]
  } else if (scene === 'indexed') {
    nodes = [{ rel: 'inbox.md', kind: 'Note', size: 12, mtimeMs: 1_700_000_000_000, state: 'Embedded' }]
  }
  // Folders made during a test show up on the next re-list, or "the tester saw the folder" cannot be asserted at all.
  const created: StubNode[] = madeFolders.current.map((rel) => ({
    rel,
    kind: 'Folder',
    size: 0,
    mtimeMs: 1_700_000_000_000,
    state: null,
  }))
  // `walk.rs` sorts by the bytes of `rel`. A fixture in any other order means a positional assertion is measuring
  // the fixture rather than the window.
  const gone = (rel: string) => deleted.current.some((d) => rel === d || rel.startsWith(`${d}/`))
  return { ...base, nodes: [...nodes, ...created].filter((n) => !gone(n.rel)).sort((a, b) => (a.rel < b.rel ? -1 : a.rel > b.rel ? 1 : 0)) }
})
/** Whether `open_vault` succeeds. A folder can be chosen and then refused — missing, unreadable, nested in another. */
const openVaultSays = vi.hoisted(() => ({ fails: false }))
/** Which folder the stub has a session for. Core answers `no vault is open` until one is opened, and answers *that*
 *  folder afterwards — a stub that installs a session in `open_vault` while `create_note` still says no vault is open
 *  lets a test claim an intention finished when the command was refused. */
const session = vi.hoisted(() => ({ current: null as string | null }))
/** Folders created during a test, so a re-list can show them. Without this the stub answers the same two rows before
 *  and after a create, and "the tester saw the folder" cannot be asserted at all. */
const madeFolders = vi.hoisted(() => ({ current: [] as string[] }))
/** What `rename_entry` answers. Empty means the rename worked; `{ taken: true }` is core's "that name exists". */
const renameCommands = vi.hoisted(() => ({ current: [] as { taken?: boolean }[] }))
/** Reliably trashed during a test. A stub that keeps answering with a folder the window was told it deleted cannot
 *  show what happens to a destination that has stopped existing. */
const deleted = vi.hoisted(() => ({ current: [] as string[] }))

/** Whether `read_note` answers with note-processor's catalogue (read-only) for `INDEX.md`. */
const readNoteSays = vi.hoisted(() => ({ catalogue: false }))

/** What `set_consent` hands back: np's own answer to the button (np 0.5.x). */
const consentAnswer = vi.hoisted(() => ({ current: 'accepted' as 'accepted' | 'refused' }))

/** Set by one test to make `search_vault` answer a slow query *later* than the query typed after it — the order np
 *  is free to hand back in, and the reason the window has to know which answer belongs on screen. */
const slowSearch = vi.hoisted(() => ({ on: false }))
/** A second folder in the registry's recents, for the test about reopening it. */
const extraRecent = vi.hoisted(() => ({ current: null as string | null }))
/** Whether note-processor's settings name an engine and a model. False is the state behind the consent card:
    consent was given, and nothing was fetched. */
const incompleteSettings = vi.hoisted(() => ({ current: false }))
/** Every path the window asked the file manager to reveal, in order. */
const revealed = vi.hoisted(() => ({ current: [] as string[] }))
/** External links the window asked the browser to open. */
const opened = vi.hoisted(() => ({ current: [] as string[] }))
/** The OS notifier: what permission the window was told it had, and what it actually sent. */
const notified = vi.hoisted(() => ({
  /** What the OS already said. `not-determined` is what a first run looks like. */
  permission: 'granted' as 'granted' | 'denied' | 'not-determined',
  /** What a prompt would answer if the window asked — and, after it asks, what it now believes. */
  answer: 'granted' as 'granted' | 'denied',
  asked: 0,
  sent: [] as { title: string; body: string }[],
}))
/** Whether the window believes it has focus — the other half of "should I notify?". */
const focused = vi.hoisted(() => ({ current: true }))
/** Whether the journal opened a file this run. False is what a broken state folder looks like. */
const noLog = vi.hoisted(() => ({ current: false }))
/** The window's event listeners, so a test can be the backend: fire `ingest://event` and watch what the tree
 *  does about it. */
const handlers = vi.hoisted(() => new Map<string, (payload: unknown) => void>())
/** The chat service, as core would answer it: its settings, whether this folder allowed the server, and what a send
 *  does. `hold` keeps an answer running until Stop, the way a slow model does. */
const chatStub = vi.hoisted(() => {
  const unset = { baseUrl: '', model: '', useTools: true, notesPerSearch: 8, rerankBaseUrl: '', rerankModel: '', maxRounds: 24, writes: 'ask' }
  return {
    unset,
    status: { settings: { ...unset }, chatTokenSaved: false, rerankTokenSaved: false, ready: false, secretError: null as string | null },
    allowed: false,
    hold: false,
    fail: null as { kind: string; message: string } | null,
    release: null as (() => void) | null,
    sent: [] as Record<string, unknown>[],
    allowedHosts: [] as unknown[],
    saved: [] as Record<string, unknown>[],
    tokens: [] as Record<string, unknown>[],
    tests: [] as Record<string, unknown>[],
    approvals: [] as Record<string, unknown>[],
    /** What `chat_send` streams before it answers; tests that need tool steps or approvals set their own. */
    script: null as null | ((emit: (event: unknown) => void) => Promise<unknown>),
    shared: { shared: false, sharedSaved: false, secretError: null as string | null },
    okf: [] as Record<string, unknown>[],
    stops: 0,
    resets: 0,
    warms: 0,
  }
})
/** What core says about versions. `null` answers like a core without the command (rejects), so every older test runs
 *  exactly as before; the history tests set a status, and record what the window asked to restore. */
const historyStub = vi.hoisted(() => ({
  status: null as Record<string, unknown> | null,
  restored: [] as Record<string, unknown>[],
}))
/** The rendered view and the OKF panel's commands, answered by `src/dev/fakeEditor.ts`, and every call made. */
const editorStub = vi.hoisted(() => ({ calls: [] as { cmd: string; args: Record<string, unknown> }[] }))
/** The bundle and import commands: what the window asked for, and the bundles core would report. */
const okfStub = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  bundles: [] as { rel: string; okfVersion: string | null; title: string | null; description: string | null; license: string | null }[],
  bundleConcepts: [] as { path: string; type: string; title: string; description: string }[],
  looseNotes: [] as { rel: string; title: string; words: number; isConcept: boolean; isTodayDaily: boolean }[],
  source: {
    sourceId: 'policy',
    kind: 'docx',
    origin: '',
    fileName: 'Policy.docx',
    title: 'Travel policy',
    author: null,
    modified: null,
    markdown: '# Travel\n\nBudget 1200 EUR.\n',
    sha256: '0'.repeat(64),
    warnings: [] as string[],
  },
}))
/** Notes whose disk hash is the real SHA-256 of their text, so the editor's own save path runs (every other stub
 *  answers a made-up hash, which the editor rightly reads as a file that changed on disk). */
const hashedNotes = vi.hoisted(() => new Map<string, string>())
/** The embedding server row, as core would answer it, and every command the window sent it. */
const serverStub = vi.hoisted(() => {
  const fresh = () => ({
    settings: { baseUrl: '', model: '', dim: null as number | null, prefixDoc: '', prefixQuery: '' },
    tokenSaved: false,
    ready: false,
    host: null as string | null,
    place: null as string | null,
    secretError: null,
    inUse: false,
    allowedHere: false,
    npSupports: true,
  })
  return { fresh, view: fresh(), calls: [] as { cmd: string; args: Record<string, unknown> }[] }
})
const usabilityStub = vi.hoisted(() => ({
  links: {
    indexed: true,
    incoming: [] as { src: string; line: number; kind: string; target: string; snippet: string }[],
    outgoing: [] as { dst: string | null; line: number; kind: string; target: string }[],
    unresolved: [] as { src: string; line: number; kind: string; target: string; snippet: string }[],
  },
  relinkPlan: null as null | {
    from: string
    to: string
    edits: {
      id: string
      src: string
      line: number
      colStart: number
      colEnd: number
      before: string
      after: string
      ambiguous: boolean
      snippet: string
    }[]
  },
  appliedRelinks: [] as unknown[],
  savedImages: [] as { name: string; base64: string }[],
  extras: {
    images: [] as {
      rel: string
      name: string
      size: number
      mtimeMs: number | null
      altTexts: string[]
      linkedNotes: string[]
    }[],
    tags: [] as { tag: string; count: number; notes: string[] }[],
  },
}))

const isTauri = vi.hoisted(() => vi.fn(() => true))
vi.mock('@tauri-apps/api/core', () => ({
  isTauri,
  invoke: (cmd: string, args?: Record<string, unknown>) => {
    commands.push(cmd)
    void args
    switch (cmd) {
      case 'registry_info':
        return Promise.resolve(
          scenario.current === 'empty'
            ? { recent: [], consent: 'undecided' }
            : {
                recent:
                  scenario.current === 'vault' && extraRecent.current
                    ? ['C:\\notes', extraRecent.current]
                    : ['C:\\notes'],
                consent: 'undecided',
              },
        )
      case 'open_vault':
        if (openVaultSays.fails) {
          return Promise.reject({ kind: 'io', message: 'C:\\gone is not a folder any more' })
        }
        // The listing answers for the folder that was asked for. Handing back the same path every time hid a real
        // bug: the window could not tell a new folder from a re-list of the one already open.
        {
          const asked = (args as { path?: string } | undefined)?.path ?? 'C:\\notes'
          session.current = asked
          return Promise.resolve(listingFor(scenario.current, asked))
        }
      case 'app_info':
        return Promise.resolve({
          jottVersion: '0.0.5',
          np: { found: true, version: NP_STUB_VERSION, source: 'bundled', path: 'C:\\Program Files\\Jott\\np\\np.exe' },
          dataDir: 'C:\\Users\\you\\AppData\\Roaming\\jott',
          logPath: 'C:\\Users\\you\\AppData\\Roaming\\jott\\logs\\jott.jsonl',
          repoUrl: 'https://github.com/Ex-Bot-01/jott',
          releasesUrl: 'https://github.com/Ex-Bot-01/jott/releases',
          docsUrl: 'https://github.com/Ex-Bot-01/jott/blob/main/docs/testing-on-windows.md',
          diagnostics: `Jott 0.0.5 · https://github.com/Ex-Bot-01/jott\nnp ${NP_STUB_VERSION} from bundled (C:\\Program Files\\Jott\\np\\np.exe)`,
        })
      case 'embeddings_status':
        // Core answers this through `app.current()?`, which refuses with *no vault is open* — a first-run window must
        // not get a friendly answer here, or the guard in App that keeps the dot away can be deleted and the suite stays
        // green while a dot reading "embeddings off" appears on a machine with nothing open.
        if (session.current === null) {
          return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        }
        // `models.list` goes to np's reader connection, which has to start that child and can wait behind nothing but
        // its own startup — long enough for a folder switch to overtake it. That race is the subject of a test below.
        // Snapshot what np "knows" when the request arrives, not when it answers. Reading the switch inside the timer
        // made every slow-answer test harmless: the delayed reply carried the *new* folder's facts, so there was no
        // stale answer to drop and the guard under test could be deleted with the suite green.
        if (statusFails.on) return Promise.reject({ kind: 'npGone', message: 'np did not answer within 30 s' })
        const payload = { ...modelStatus.current, ...statusExtras.current }
        const first = slowStatus.on && slowStatus.served === 0
        slowStatus.served += 1
        if (first) {
          return new Promise((resolve) => setTimeout(() => resolve(payload), 400))
        }
        return Promise.resolve(payload)
      case 'search_vault': {
        searchCalls.push({ ...(args ?? {}) })
        const query = String((args as { query?: string } | undefined)?.query ?? '')
        if (rerankStub.on && query === 'kaffee') {
          const reranked = Boolean((args as { rerank?: boolean } | undefined)?.rerank)
          const row = (path: string, before: number | null, after: number | null, score: number | null) => ({
            path,
            snippet: `${path} mentions Kaffee`,
            kind: 'note',
            score: 0.016,
            bm25: 1.4,
            cosine: null,
            matchedExactly: true,
            rerankScore: score,
            rerankRankBefore: before,
            rerankRankAfter: after,
          })
          return Promise.resolve({
            hits: reranked
              ? [row('bills.md', 2, 1, 4.2), row('coffee.md', 1, 2, -0.6)]
              : [row('coffee.md', null, null, null), row('bills.md', null, null, null)],
            mode: 'keyword',
            vectors: false,
            offline: false,
            reason: null,
            indexed: true,
            keywordUsed: true,
            semanticUsed: false,
            notice: null,
            prefixUsed: false,
            prefixTerms: [],
            rerank: reranked
              ? { ran: true, reason: null, notice: null, candidates: 2 }
              : { ran: false, reason: 'disabled', notice: null, candidates: 0 },
          })
        }
        if (widening.on) {
          return Promise.resolve({
            hits: [
              {
                path: 'family.md',
                snippet: 'my grandmother kept a jar of kumquats',
                kind: 'note',
                // Measured against np 0.5.1 on a keyword hit; a fixture of `1.1` would never exercise the rounding
                // this module exists for.
                score: 0.01639344262295082,
                bm25: null,
                cosine: 0.82,
                matchedExactly: false,
              },
            ],
            mode: 'hybrid',
            vectors: true,
            offline: false,
            reason: null,
            indexed: true,
            keywordUsed: true,
            semanticUsed: true,
            notice: null,
            prefixUsed: true,
            prefixTerms: ['grand'],
          })
        }
        const hit = (path: string, snippet: string) => ({
          hits: [
            {
              path,
              snippet,
              kind: 'note',
              score: 0.016129032258064516,
              bm25: 1.4,
              cosine: null,
              // This stub stands for a backend that has no word-beginning flag: unknown, not "matched exactly".
              matchedExactly: null,
            },
          ],
          mode: 'keyword',
          vectors: false,
          offline: false,
          reason: null,
          // np 0.4.0's four extra keys. `indexed: true` here even though the fixture's tree shows a note still
          // waiting to be indexed — which is exactly the disagreement the window has to settle in np's favour.
          indexed: searchSays.indexed,
          keywordUsed: true,
          semanticUsed: false,
          notice: null,
          prefixUsed: null,
          prefixTerms: [],
        })
        if (slowSearch.on && query === 'kumquat') {
          return new Promise((resolve) => setTimeout(() => resolve(hit('stale.md', '…an old kumquat page…')), 400))
        }
        // `grand` is empty unless the widened fixture is switched on — which is how the offer test reaches a folder
        // that is indexed, whole-word-empty, and widened-with-a-hit.
        if (/zzz/.test(query) || (!widening.on && query === 'grand')) {
          // An empty list carries the same four keys as a full one — that is rather the point of note-processor#5.
          return Promise.resolve({
            hits: [],
            mode: 'hybrid',
            vectors: false,
            offline: false,
            reason: null,
            indexed: searchSays.indexed,
            keywordUsed: true,
            semanticUsed: false,
            notice: null,
            prefixUsed: null,
            prefixTerms: [],
          })
        }
        return Promise.resolve(hit('inbox.md', '…a kumquat tree in the corner…'))
      }
      case 'read_note': {
        const rel = String((args as { rel?: string } | undefined)?.rel ?? 'inbox.md')
        if (hashedNotes.has(rel)) {
          const text = hashedNotes.get(rel)!
          return import('node:crypto').then(({ createHash }) => {
            const hash = createHash('sha256').update(text, 'utf8').digest('hex')
            return { rel, text, hash, diskHash: hash, diskMtimeMs: 1_700_000_000_000, mirrored: null }
          })
        }
        if (rel === 'INDEX.md' && readNoteSays.catalogue) {
          // What np publishes at the vault root: readable, and not Jott's to write.
          return Promise.resolve({
            rel,
            text: '# INDEX\n_generated by note-processor; do not edit_\n',
            hash: 'c'.repeat(64),
            diskHash: 'c'.repeat(64),
            diskMtimeMs: 1_700_000_000_000,
            mirrored: null,
            readonly: true,
          })
        }
        if (rel === 'family.md') {
          // Written so whole-word marking and prefix marking disagree: whole words mark the letters inside both
          // *agrand* and *grandmother*; prefix rules mark only the one that starts a word.
          return Promise.resolve({
            rel,
            text: '# Family\n\nthe agrand family kept a grandmother here\n',
            hash: 'f'.repeat(64),
            diskHash: 'f'.repeat(64),
            diskMtimeMs: 1_700_000_000_000,
            mirrored: null,
          })
        }
        return Promise.resolve({
          rel: 'inbox.md',
          text: '# Inbox\n\nA kumquat tree in the corner.\n',
          hash: 'a'.repeat(64),
          diskHash: 'a'.repeat(64),
          diskMtimeMs: 1_700_000_000_000,
          mirrored: null,
        })
      }
      case 'mirror_buffer':
      case 'discard_mirror':
        // The editor mirrors a dirty buffer on a timer. A test that ends before that timer fires would otherwise
        // reject into the void, and Vitest reads one unhandled rejection as a failed run even when every assertion
        // passed — so every command the window can legitimately send gets a stub, not just the ones a test waits on.
        // `null`, because that is what `Result<(), IpcError>` is over the wire: answering `undefined` here is the same
        // fiction that was removed from `create_folder`, one command away from where the window happens to look.
        return Promise.resolve(null)
      case 'set_consent':
        return Promise.resolve(
          consentAnswer.current === 'accepted'
            ? {
                granted: true,
                npRefused: null,
                changed: ['embeddings.provider', 'embeddings.model'],
                provider: 'local-model',
                model: 'embeddinggemma-2',
                persistedTo: 'C:\\Users\\chris\\AppData\\Roaming\\note-processor\\config.toml',
                fetchBytes: 309_855_456,
                autoFetch: 'written',
                autoFetchError: null,
              }
            : {
                granted: true,
                npRefused: 'config io: no pinned model "no-such": this build can name "embeddinggemma-2"',
                changed: [],
                provider: null,
                model: null,
                persistedTo: null,
                fetchBytes: null,
                autoFetch: 'untouched',
                autoFetchError: null,
              },
        )
      case 'embeddings_help':
        // What np's settings actually say. `incompleteSettings` is the state behind a tester's report: consent was
        // given, and np still has no embedding engine turned on.
        return Promise.resolve(
          incompleteSettings.current
            ? {
                gap: 'providerMissing' as const,
                provider: null,
                modelId: null,
                autoFetch: true,
                configPath: 'C:\\Users\\chris\\AppData\\Roaming\\note-processor\\config.toml',
                linesToAdd: ['[embeddings]', 'provider = "local-model"', 'model = "embeddinggemma-2"'],
              }
            : { gap: 'ready' as const, provider: 'local-model', modelId: 'embeddinggemma-2', autoFetch: true, configPath: null, linesToAdd: [] },
        )
      case 'embeddings_offer':
        // What core says about setting semantic search up. `null` means "nothing to offer", which is the arm
        // every other scenario takes: a vault with no notes waiting, or bytes already on disk.
        return Promise.resolve(
          scenario.current === 'needs-embedding'
            ? { modelId: 'embeddinggemma-2', bytes: 309_855_456, dataDir: 'C:\\Users\\chris\\AppData\\Roaming\\note-processor\\models' }
            : null,
        )
      case 'diagnostics':
        // The drawer's snapshot: what this run is talking to, and what it has been asked so far.
        return Promise.resolve({
          runtime: {
            npVersion: NP_STUB_VERSION,
            npPath: 'D:\\Jott\\np\\np.exe',
            protocol: 1,
            writer: 'up',
            reader: 'idle',
            dataDir: 'C:\\Users\\chris\\AppData\\Roaming\\note-processor',
            logPath: noLog.current
              ? null
              : 'C:\\Users\\chris\\AppData\\Roaming\\jott\\logs\\jott.jsonl',
            logBytes: 4096,
            consent: 'undecided',
            autoFetch: false,
          },
          recent: [{ atMs: 1_700_000_000_000, kind: 'request', method: 'scan', outcome: 'applied', elapsedMs: 12, detail: null }],
          queue: { waiting: 0, heldForConsent: 0, backoff: null, retryInMs: null },
          vault: { notes: 1, embedded: 0, indexed: 1, waiting: 0, refused: 0, warnings: 0 },
        })
      case 'create_folder':
        moveCalls.current.push({ cmd, ...(args as Record<string, unknown>) })
        if (session.current === null) {
          // Core has no session to make a folder in. Stubbing this as a success is how the window could look
          // correct while its first-run buttons did nothing at all.
          return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        }
        madeFolders.current.push(String((args as { rel?: string } | undefined)?.rel ?? ''))
        if (moveSays.createFails) {
          // The shape Tauri hands back for a refused command: an object with a sentence in it.
          return Promise.reject({ kind: 'io', message: 'could not create ideas: permission denied' })
        }
        // `Result<(), IpcError>` over the wire is `null`. A stub that invented an object here let the window read
        // every real success as a failure and skip the refresh that follows one.
        return Promise.resolve(null)
      case 'create_note': {
        moveCalls.current.push({ cmd, ...(args as Record<string, unknown>) })
        if (session.current === null) {
          return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        }
        return Promise.resolve({ hash: 'c'.repeat(64), mtimeMs: 1_700_000_000_500 })
      }
      case 'move_entry':
        moveCalls.current.push({ cmd, ...(args as Record<string, unknown>) })
        if (moveSays.moveFails) {
          return Promise.reject({ kind: 'intoItself', message: 'cannot move a folder into itself' })
        }
        // What core actually sends for `Result<(), IpcError>`: null. The window must tell "nothing to report" from
        // "it failed" without pretending the wire carries more than it does.
        return Promise.resolve(null)
      case 'ingest_all':
        return Promise.resolve(null)
      case 'delete_entry': {
        // Core answers with the sentence it wants shown. Without this case every delete test would have been asserting
        // against the stub's confession ("a command nobody stubbed") rather than against behaviour.
        const rel = String((args as { rel?: string } | undefined)?.rel ?? '')
        deleted.current.push(rel)
        return Promise.resolve(`Moved ${rel} to the trash`)
      }
      case 'rename_entry':
        if (renameCommands.current.some((r) => r.taken)) {
          return Promise.reject({ kind: 'alreadyExists', message: 'a note called taken.md is already here' })
        }
        return Promise.resolve({ moved: [], linkReport: null })
      case 'save_note': {
        const { rel, text } = args as { rel: string; text: string }
        if (hashedNotes.has(rel)) {
          // Core answers the hash of the bytes that landed; a made-up one would read as typing that never got saved.
          hashedNotes.set(rel, text)
          return import('node:crypto').then(({ createHash }) => ({
            hash: createHash('sha256').update(text, 'utf8').digest('hex'),
            mtimeMs: 1_700_000_000_500,
          }))
        }
        return Promise.resolve({ hash: 'b'.repeat(64), mtimeMs: 1_700_000_000_500 })
      }
      case 'history_status':
      case 'history_enable':
        if (historyStub.status === null) return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        if (cmd === 'history_enable') historyStub.status = { ...historyStub.status, enabled: true }
        return Promise.resolve(historyStub.status)
      case 'history_versions':
        return Promise.resolve([
          { id: 'a'.repeat(40), at: 1_700_000_000, message: 'Jott: saved inbox.md', rel: 'inbox.md' },
        ])
      case 'history_version_text':
        return Promise.resolve('an older line\n')
      case 'history_restore':
        historyStub.restored.push({ ...(args ?? {}) })
        return Promise.resolve({ hash: 'd'.repeat(64), mtimeMs: 1_700_000_001_000 })
      case 'list_vault':
        if (session.current === null) {
          // With no session open, core refuses rather than inventing an empty listing (`app.current()?` in the shell).
          // The `{ vault: '' }` this stub used to answer is a state that cannot happen, and it let every "no folder is
          // open" test describe a window that was quietly holding one.
          return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        }
        return Promise.resolve(listingFor(scenario.current, session.current))
      case 'embedding_model':
        if (session.current === null) return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        embeddingStub.status ??= embeddingStub.fresh()
        return Promise.resolve({ ...embeddingStub.status })
      case 'download_embedding_model':
        embeddingStub.downloads += 1
        embeddingStub.status = { ...(embeddingStub.status ?? embeddingStub.fresh()), present: true, busy: null }
        return Promise.resolve({ ...embeddingStub.status })
      case 'cancel_model_download':
        return Promise.resolve()
      case 'prepare_reranker':
      case 'reranker_status':
        if (session.current === null) return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        return Promise.resolve({
          supported: true,
          npVersion: '0.7.0',
          modelId: 'bge-reranker-v2-m3',
          present: true,
          state: 'present, size matches the pin',
          downloading: null,
          busy: null,
          error: null,
          manual: { url: 'https://example.invalid/m.gguf', fileName: 'm.gguf', sha256: 'd'.repeat(64), bytes: 635674432 },
          topN: null,
          topNDefault: 5,
          configPath: null,
          ...rerankerOver.current,
        })
      case 'open_today':
        return Promise.resolve({ rel: `daily/${String(args?.today)}.md`, created: false, carriedFrom: null, carried: 0, tagged: 0, untagged: 0 })
      case 'list_items':
        return Promise.resolve({ indexed: true, total: todayStub.items.length, truncated: false, items: todayStub.items })
      case 'set_task_done':
        todayStub.ticks.push({ ...args })
        return todayStub.refuse
          ? Promise.reject({ kind: 'changedOnDisk', message: 'line 6 of daily/x.md no longer says "Send offer"' })
          : Promise.resolve({ hash: 'h', mtimeMs: 1 })
      case 'chat_status':
        return Promise.resolve(structuredClone(chatStub.status))
      case 'chat_save_settings': {
        const settings = (args as { settings: typeof chatStub.unset }).settings
        chatStub.saved.push(settings)
        chatStub.status = { ...chatStub.status, settings: { ...settings }, ready: Boolean(settings.baseUrl && settings.model) }
        return Promise.resolve(structuredClone(chatStub.status))
      }
      case 'chat_set_token':
        chatStub.tokens.push({ ...args })
        chatStub.status = { ...chatStub.status, chatTokenSaved: Boolean((args as { token: string | null }).token) }
        return Promise.resolve(structuredClone(chatStub.status))
      case 'chat_test':
        chatStub.tests.push({ ...args })
        return Promise.resolve(['gemma3', 'qwen3'])
      case 'chat_allow':
        chatStub.allowedHosts.push((args as { hosts: unknown }).hosts)
        chatStub.allowed = true
        return Promise.resolve()
      case 'chat_send': {
        chatStub.sent.push({ ...args })
        if (!chatStub.allowed) {
          return Promise.reject({
            kind: 'consentNeeded',
            message: 'Allow note text from this folder to go to the chat server first.',
            hosts: [{ host: 'localhost:1234', place: 'thisComputer', role: 'chat' }],
          })
        }
        if (chatStub.fail) return Promise.reject(chatStub.fail)
        const emit = handlers.get('chat://event')
        if (chatStub.script) return chatStub.script((event) => emit?.(event))
        emit?.({ type: 'step', text: 'searched “inbox” · 1 note' })
        emit?.({ type: 'text', text: 'It is in ' })
        if (chatStub.hold) {
          return new Promise((_, reject) => {
            chatStub.release = () => reject({ kind: 'stopped', message: 'Stopped.' })
          })
        }
        emit?.({ type: 'text', text: '`inbox.md`.' })
        return Promise.resolve({ text: 'It is in `inbox.md`.', used: ['inbox.md'], toolsRefused: false })
      }
      case 'chat_stop':
        chatStub.stops += 1
        chatStub.release?.()
        return Promise.resolve(true)
      case 'chat_reset':
        chatStub.resets += 1
        return Promise.resolve()
      case 'chat_warm':
        chatStub.warms += 1
        return Promise.resolve()
      case 'chat_approve':
        chatStub.approvals.push({ ...args })
        return Promise.resolve(true)
      case 'tokens_status':
        return Promise.resolve(structuredClone(chatStub.shared))
      case 'tokens_set_shared':
        chatStub.shared = { ...chatStub.shared, shared: Boolean((args as { on: boolean }).on) }
        return Promise.resolve(structuredClone(chatStub.shared))
      case 'tokens_set_shared_token':
        chatStub.tokens.push({ slot: 'shared', token: (args as { token: string | null }).token })
        chatStub.shared = { ...chatStub.shared, sharedSaved: Boolean((args as { token: string | null }).token) }
        return Promise.resolve(structuredClone(chatStub.shared))
      case 'okf_convert':
        chatStub.okf.push({ ...args })
        return Promise.resolve({
          text: '---\ntype: Idea\ntitle: Inbox\n---\n\n# Inbox\n',
          model: 'qwen3',
          cut: false,
          check: { errors: [], warnings: [] },
        })
      case 'okf_verify': {
        const { text, reviewer } = args as { text: string; reviewer: string }
        chatStub.okf.push({ verify: reviewer })
        return import('./dev/fakeEditor').then((fake) => fake.fakeVerify(text, reviewer, '2026-12-08T12:00:00Z'))
      }
      case 'okf_accept': {
        const { text, reviewer } = args as { text: string; original: string; reviewer: string | null }
        chatStub.okf.push({ accept: reviewer })
        if (!reviewer) return Promise.resolve(text)
        return Promise.resolve(text.replace(/\n---\n/, `\nverified: { by: "human:${reviewer}", at: "2026-12-08T12:00:00Z" }\n---\n`))
      }
      case 'okf_bundles':
      case 'okf_bundle_init':
      case 'okf_bundle_check':
      case 'okf_bundle_refresh':
      case 'okf_import_read':
      case 'okf_import_propose':
      case 'okf_import_write':
      case 'okf_bundle_concepts':
      case 'okf_file_into_bundle':
      case 'okf_loose_notes':
      case 'okf_cluster_propose':
      case 'okf_cluster_write': {
        okfStub.calls.push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) })
        if (cmd === 'okf_bundles') return Promise.resolve(structuredClone(okfStub.bundles))
        if (cmd === 'okf_bundle_concepts') return Promise.resolve(structuredClone(okfStub.bundleConcepts))
        if (cmd === 'okf_file_into_bundle') {
          const req = (args as { request: { sourceRel: string; bundle: string; conceptPath: string; archiveOriginal?: boolean; allowOverwrite?: boolean } }).request
          const conceptRel = `${req.bundle}/${req.conceptPath}`
          return Promise.resolve({
            conceptRel,
            bundle: req.bundle,
            archivedTo: req.archiveOriginal !== false ? `${req.bundle}/references/originals/archived.md.txt` : null,
            merged: Boolean(req.allowOverwrite),
            relinked: ['other.md'],
            ambiguousLinks: [],
            indexes: [`${req.bundle}/index.md`],
          })
        }
        if (cmd === 'okf_loose_notes') return Promise.resolve(structuredClone(okfStub.looseNotes))
        if (cmd === 'okf_cluster_propose') {
          const req = (args as { request: { bundle: string; rels: string[] } }).request
          return Promise.resolve({
            bundle: req.bundle,
            model: 'qwen3',
            concepts: [
              {
                path: 'projects/data-platform.md',
                title: 'Data Platform',
                sourceRels: req.rels,
                text: '---\ntype: Project\ntitle: Data Platform\n---\n\n# Data Platform\n',
                check: { errors: [], warnings: [] },
                grounding: [],
                mergesExisting: false,
              },
            ],
            problems: [],
            warnings: [],
          })
        }
        if (cmd === 'okf_cluster_write') {
          const acc = (args as { accepted: { bundle: string; concepts: { path: string; sourceRels: string[] }[]; archiveOriginals: boolean } }).accepted
          return Promise.resolve({
            bundle: acc.bundle,
            concepts: acc.concepts.map((c) => `${acc.bundle}/${c.path}`),
            archived: acc.archiveOriginals ? acc.concepts.flatMap((c) => c.sourceRels).map((_, i) => `${acc.bundle}/references/originals/n${i}.md.txt`) : [],
            relinked: [],
            ambiguousLinks: [],
            indexes: [`${acc.bundle}/index.md`],
          })
        }
        if (cmd === 'okf_bundle_init') {
          const b = (args as { bundle: { folder: string; title: string; description: string; license: string | null } }).bundle
          const made = { rel: b.folder, okfVersion: '0.3', title: b.title, description: b.description, license: b.license }
          okfStub.bundles.push(made)
          return Promise.resolve(made)
        }
        if (cmd === 'okf_bundle_check') {
          return Promise.resolve({
            bundle: (args as { bundle: string }).bundle,
            okfVersion: '0.3',
            concepts: 2,
            filesChecked: 4,
            errors: 1,
            warnings: 0,
            info: 0,
            findings: [{ path: 'knowledge/notes/a.md', line: 3, level: 'error', code: 'E101', message: 'type is missing' }],
          })
        }
        if (cmd === 'okf_bundle_refresh') return Promise.resolve(['knowledge/index.md'])
        if (cmd === 'okf_import_read') {
          const { paths } = args as { paths: string[]; urls: string[] }
          return Promise.resolve(paths.map((input) => ({ input, source: { ...okfStub.source, origin: input }, error: null })))
        }
        if (cmd === 'okf_import_propose') {
          return Promise.resolve({
            model: 'qwen3',
            concepts: [
              { path: 'notes/travel.md', title: 'Travel', sourceIds: ['policy'], text: '---\ntype: Policy\ntitle: Travel\n---\n\nBudget 1200 EUR.[^policy]\n', check: { errors: [], warnings: [] }, grounding: [], exists: false },
              { path: 'notes/old.md', title: 'Old', sourceIds: ['policy'], text: '---\ntype: Policy\ntitle: Old\n---\n\nOld.\n', check: { errors: [], warnings: [] }, grounding: ['"999" is not in policy'], exists: true },
            ],
            problems: [],
            warnings: [],
          })
        }
        const accepted = (args as { accepted: { bundle: string; concepts: { path: string }[] } }).accepted
        return Promise.resolve({ concepts: accepted.concepts.map((c) => `${accepted.bundle}/${c.path}`), originals: [], indexes: [`${accepted.bundle}/index.md`] })
      }
      case 'okf_cancel':
        return Promise.resolve(false)
      case 'render_markdown':
      case 'okf_fields':
      case 'okf_set_fields':
      case 'okf_make_concept':
      case 'okf_stamp_generated': {
        const a = args as { text: string; edits: import('./lib/ipc').FieldEdit[]; author: string | null; verified?: boolean }
        editorStub.calls.push({ cmd, args: { ...a } })
        return import('./dev/fakeEditor').then((fake) => {
          if (cmd === 'render_markdown') return fake.fakeRender(a.text)
          if (cmd === 'okf_fields') return fake.fakeOkfFields(a.text)
          if (cmd === 'okf_set_fields') return fake.fakeSetFields(a.text, a.edits)
          if (cmd === 'okf_make_concept') return fake.fakeMakeConcept(a.text, a.edits, a.author, '2026-12-15T06:00:00Z', Boolean(a.verified))
          return fake.fakeStampGenerated(a.text, a.author ?? '', '2026-12-15T07:00:00Z')
        })
      }
      case 'embed_server_status':
      case 'embed_server_save':
      case 'embed_server_set_token':
      case 'embed_server_test':
      case 'embed_server_use':
      case 'embed_server_allow': {
        serverStub.calls.push({ cmd, args: { ...(args ?? {}) } })
        const v = serverStub.view
        if (cmd === 'embed_server_test') return Promise.resolve(1024)
        if (cmd === 'embed_server_save') {
          const settings = (args as { settings: typeof v.settings }).settings
          serverStub.view = { ...v, settings: { ...settings }, ready: Boolean(settings.baseUrl && settings.model && settings.dim), host: 'box.lan:8080', place: 'network' }
        }
        if (cmd === 'embed_server_set_token') serverStub.view = { ...v, tokenSaved: Boolean((args as { token: string | null }).token) }
        if (cmd === 'embed_server_use') serverStub.view = { ...v, inUse: Boolean((args as { on: boolean }).on) }
        if (cmd === 'embed_server_allow') serverStub.view = { ...v, allowedHere: true }
        return Promise.resolve(structuredClone(serverStub.view))
      }
      case 'list_links':
        if (session.current === null) return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        return Promise.resolve(structuredClone(usabilityStub.links))
      case 'preview_relink': {
        const { from, to } = args as { from: string; to: string }
        if (usabilityStub.relinkPlan) return Promise.resolve(structuredClone(usabilityStub.relinkPlan))
        return Promise.resolve({ from, to, edits: [] })
      }
      case 'apply_relink': {
        const edits = JSON.parse(JSON.stringify((args as { edits: { src: string }[] }).edits)) as { src: string }[]
        usabilityStub.appliedRelinks.push(edits)
        return Promise.resolve([...new Set(edits.map((e) => e.src))])
      }
      case 'save_image_asset': {
        const { name, base64 } = args as { name: string; base64: string }
        usabilityStub.savedImages.push({ name, base64 })
        const stem = name.replace(/\.[^.]+$/, '').replace(/[^a-zA-Z0-9_-]/g, '-') || 'image'
        const rel = `assets/${stem}.png`
        return Promise.resolve({ rel, alt: stem.replace(/[-_]/g, ' '), deduplicated: false })
      }
      case 'read_vault_image': {
        const rel = String((args as { rel?: string } | undefined)?.rel ?? 'assets/image.png')
        const png1x1 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
        return Promise.resolve({ rel, mime: 'image/png', base64: png1x1, size: 68 })
      }
      case 'vault_index_extras':
        if (session.current === null) return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        return Promise.resolve(structuredClone(usabilityStub.extras))
      case 'resolve_entry_path': {
        if (session.current === null) return Promise.reject({ kind: 'noVault', message: 'no vault is open' })
        const rel = (args as { rel?: string | null } | undefined)?.rel
        return Promise.resolve(rel ? `${session.current}\\${rel.replace(/\//g, '\\')}` : session.current)
      }
      default:
        return Promise.reject(new Error(`the window asked for a command nobody stubbed: ${cmd}`))
    }
  },
}))

vi.mock('@tauri-apps/plugin-opener', () => ({
  // The window may open links externally and reveal one file in the folder it lives in — that is the whole surface
  // the capability set grants, and a call outside it fails at runtime rather than here.
  openUrl: (url: string) => {
    opened.current.push(url)
    return Promise.resolve()
  },
  revealItemInDir: (path: string) => {
    revealed.current.push(path)
    return Promise.resolve()
  },
}))

vi.mock('@tauri-apps/plugin-notification', () => ({
  isPermissionGranted: () => Promise.resolve(notified.permission === 'granted'),
  requestPermission: () => {
    notified.asked += 1
    notified.permission = notified.answer
    return Promise.resolve(notified.answer)
  },
  sendNotification: (note: { title: string; body: string }) => {
    notified.sent.push(note)
  },
}))

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ isFocused: () => Promise.resolve(focused.current) }),
}))

vi.mock('@tauri-apps/api/event', () => ({
  // Several parts of the window may listen to one event (the window and the chat panel both hear `chat://event`), so
  // `handlers` holds one function per event that calls every listener still subscribed.
  listen: async (event: string, handler: (envelope: { payload: unknown }) => void) => {
    type Dispatch = ((payload: unknown) => void) & { all: Set<(payload: unknown) => void> }
    const mine = (payload: unknown) => handler({ payload })
    const all = (handlers.get(event) as Dispatch | undefined)?.all ?? new Set<(payload: unknown) => void>()
    all.add(mine)
    const dispatch: Dispatch = Object.assign((payload: unknown) => [...all].forEach((h) => h(payload)), { all })
    handlers.set(event, dispatch)
    return () => {
      all.delete(mine)
    }
  },
}))
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: async () => picked.current ?? undefined,
  confirm: async () => confirmed.current,
}))

/** Run the app's real entry point against a fresh document, and say what it printed. */
/** Both reports as core actually sends them — every field. Partial literals used to stand in here, which meant a
    renamed wire field could be "fixed" by renaming it in the test and nothing downstream would notice. */
const scanReport = {
  added: 1,
  modified: 0,
  moved: 0,
  removed: 0,
  unchanged: 0,
  skipped: [],
  notes: 1,
  unresolved_links: 0,
  unresolved_targets: [],
  index_files: ['INDEX.md'],
  elapsed_ms: 40,
  upgrade_orphans: null,
  merged_notes: null,
  recorded_upgrade_orphans: null,
  recorded_merged_notes: null,
  unindexable: null,
}

const embedReport = {
  model: 'embeddinggemma-2',
  chunks_seen: 12,
  current: 12,
  embedded: 12,
  refused_budget: 0,
  busy_gap: 0,
  errors: 0,
  images_seen: 0,
  images_embedded: 0,
  images_refused: 0,
  images_pruned: 0,
  images_unchecked: 0,
  images_sweep_ran: false,
  image_refusals: [],
  verification: 'self-consistent, not verified',
  offline: false,
  fetched: null,
}

/** Fire an ingest event the way core does. Typed on purpose: a partial literal here used to be legal, which meant a
    renamed or dropped field on the wire could be renamed in the tests and nothing would notice (§18.5). */
function ingest(event: IngestEvent) {
  const fire = handlers.get('ingest://event')
  expect(fire, 'the window never subscribed to ingest events').toBeDefined()
  fire!(event)
}

/** Mount a fresh window. The returned handle lets a test unmount it and mount another, which is the only honest way
    to ask "does this survive closing the app?" — `localStorage` outlives the component either way, but an orphaned
    instance left mounted would keep answering events behind the next window's back. */
/** Open the settings panel and hand back its word-beginnings checkbox — that is where the choice lives now. */
async function prefixToggleInSettings(): Promise<HTMLInputElement> {
  const button = document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement | null
  expect(button, 'the header offers settings').not.toBeNull()
  button!.click()
  return (await vi.waitFor(() => {
    const el = document.querySelector('[data-testid="settings-prefix"]') as HTMLInputElement | null
    expect(el, 'the panel carries the word-beginnings choice').not.toBeNull()
    return el!
  }, { timeout: 2000 })) as HTMLInputElement
}

/** One CSS rule's own text, from a component source file. Source pins read rules, not files: prose next to a rule is
    allowed to *mention* the property it removed, and a pin that trips over that sentence tests nothing but spelling. */
function rule(source: string, selector: string): string {
  const at = source.indexOf(`${selector} {`)
  expect(at, `the stylesheet has no ${selector} rule`).not.toBe(-1)
  return source.slice(at, source.indexOf('}', at))
}

/** A whole `HistoryStatus`, as core sends it: git found, history off, nothing in the folder yet. */
function historyFixture(over: Record<string, unknown> = {}): Record<string, unknown> & { git: Record<string, unknown> } {
  return {
    git: {
      found: true,
      path: 'C:\\Program Files\\Git\\cmd\\git.exe',
      version: '2.56.0.windows.2',
      source: 'usual',
      configured: null,
      problem: null,
      install: { url: 'https://git-scm.com/downloads', commands: ['winget install --id Git.Git -e --source winget'] },
    },
    enabled: false,
    existing: 'nothing',
    insideTop: null,
    layout: null,
    cloud: null,
    identity: { name: 'Test Person', email: 'test@example.com' },
    remote: null,
    syncOffered: true,
    quietSecs: 60,
    syncOnOpenClose: false,
    tooLarge: [],
    lastVersionAtMs: null,
    pending: false,
    lastSync: null,
    problem: null,
    ...over,
  } as Record<string, unknown> & { git: Record<string, unknown> }
}

/** The window the previous test mounted, and the Svelte runtime that mounted it. Each test gets a fresh window, and
 *  the old one has to go: left mounted, its timers (the download poll every 1.5 s) keep calling commands into the next
 *  test's log. `vi.resetModules()` gives every window its own copy of the runtime, so only that copy's `unmount`
 *  can tear it down — this file's own import belongs to a different one. */
let mounted: { app: Component; unmount: (app: Component) => void; flush: () => void } | null = null

/** The search box lives in the palette now. Open it the way a person does — Ctrl+P — unless it is already open, and
 *  hand back its input. Flushed through the mounted window's own Svelte, so the palette is in the DOM on return. */
function searchBox(): HTMLInputElement {
  let box = document.querySelector('input[type="search"]') as HTMLInputElement | null
  if (!box) {
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'p', ctrlKey: true, bubbles: true }))
    mounted?.flush()
    box = document.querySelector('input[type="search"]') as HTMLInputElement | null
  }
  return box as HTMLInputElement
}

/** A command from the palette, run the way a person runs one: open it in command mode and click the row. */
function runCommand(id: string): void {
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'P', ctrlKey: true, shiftKey: true, bubbles: true }))
  mounted?.flush()
  const row = document.querySelector(`[data-command="${id}"]`) as HTMLButtonElement | null
  expect(row, `the palette offers ${id}`).not.toBeNull()
  row!.click()
  mounted?.flush()
}

/** Reopen a folder the registry remembers, from the folder menu above the tree. */
function openRecentFolder(path: string): void {
  if (!document.querySelector('[data-testid="vault-menu-list"]')) {
    ;(document.querySelector('[data-testid="vault-menu"]') as HTMLButtonElement).click()
    mounted?.flush()
  }
  const item = [...document.querySelectorAll('[data-testid="recent-folder"]')].find((b) => b.getAttribute('title') === path) as
    | HTMLButtonElement
    | undefined
  expect(item, `the folder menu lists ${path}`).not.toBeUndefined()
  item!.click()
}

/** Put the selection on `from..to` of the open note, which is what brings the format bubble up. */
function selectText(from: number, to: number): EditorView {
  const view = EditorView.findFromDOM(document.querySelector('.cm-content') as HTMLElement)!
  view.dispatch({ selection: { anchor: from, head: to } })
  mounted?.flush()
  return view
}

/** The note's ⋯ menu, opened, so its items can be clicked. */
function noteMenu(): void {
  if (!document.querySelector('[data-testid="editor-close"]')) {
    ;(document.querySelector('[data-testid="note-menu"]') as HTMLButtonElement).click()
    mounted?.flush()
  }
}

async function start(): Promise<{ errors: unknown[]; app: Component }> {
  if (mounted) {
    try {
      mounted.unmount(mounted.app)
    } catch {
      // A test that unmounted its own window already did this.
    }
    mounted = null
  }
  document.body.innerHTML = '<div id="app"></div><div id="boot"><p>Jott is starting…</p></div>'
  const errors: unknown[] = []
  vi.spyOn(console, 'error').mockImplementation((...seen: unknown[]) => {
    errors.push(seen)
  })
  vi.spyOn(console, 'warn').mockImplementation(() => {})

  // Reset first: a module imported once would not mount a second time.
  vi.resetModules()
  // `main.ts` default-exports what `mount()` returned, which is exactly what `unmount()` takes.
  const app = (await import('./main')).default as Component
  const svelte = await import('svelte')
  mounted = { app, unmount: svelte.unmount, flush: svelte.flushSync }
  return { errors, app }
}

describe('the window mounts', () => {
  beforeEach(() => {
    commands.length = 0
    statusFails.on = false
    rerankerOver.current = {}
    extraNodes.list = []
    todayStub.items = []
    todayStub.ticks = []
    todayStub.refuse = false
    searchCalls.length = 0
    rerankStub.on = false
    embeddingStub.status = null
    embeddingStub.downloads = 0
    widening.on = false
    // Every switch gets reset here — including the model-status ones, which three tests set and would otherwise hand to
    // whatever is declared after them.
    modelStatus.current = { provider: null, modelId: null, present: null, bytesTotal: null }
    statusExtras.current = { configUnreadable: false, modelsDirError: null }
    slowStatus.on = false
    slowStatus.served = 0
    consentAnswer.current = 'accepted'
    scenario.current = 'empty'
    incompleteSettings.current = false
    confirmed.current = false
    revealed.current = []
    opened.current = []
    noLog.current = false
    notified.permission = 'granted'
    notified.answer = 'granted'
    notified.asked = 0
    notified.sent = []
    focused.current = true
    moveCalls.current = []
    picked.current = null
    hashedNotes.clear()
    usabilityStub.links = { indexed: true, incoming: [], outgoing: [], unresolved: [] }
    usabilityStub.relinkPlan = null
    usabilityStub.appliedRelinks = []
    usabilityStub.savedImages = []
    usabilityStub.extras = { images: [], tags: [] }
    session.current = null
    madeFolders.current = []
    renameCommands.current = []
    deleted.current = []
    openVaultSays.fails = false
    moveSays.createFails = false
    moveSays.moveFails = false
    // Reset where they are set: both of these were restored at the *end* of their tests, so a failing assertion left
    // them moved for every test afterwards — and the ones after that went on passing for a reason nobody could see.
    searchSays.indexed = null
    readNoteSays.catalogue = false
    // Both remembered search choices are read at mount, so a leftover from the previous test would decide what this
    // one's first window asks for — and it would look like the feature working.
    localStorage.clear()
    // The first-start card belongs to the tests about it; everywhere else it would only be in the way.
    localStorage.setItem('jott.modelsIntroSeen', '1')
    handlers.clear()
    historyStub.status = null
    historyStub.restored.length = 0
    editorStub.calls.length = 0
    okfStub.calls.length = 0
    okfStub.bundles.length = 0
    okfStub.bundleConcepts.length = 0
    okfStub.looseNotes.length = 0
    hashedNotes.clear()
    chatStub.status = { settings: { ...chatStub.unset }, chatTokenSaved: false, rerankTokenSaved: false, ready: false, secretError: null }
    chatStub.allowed = false
    chatStub.hold = false
    chatStub.fail = null
    chatStub.release = null
    chatStub.sent.length = 0
    chatStub.allowedHosts.length = 0
    chatStub.saved.length = 0
    chatStub.tokens.length = 0
    chatStub.tests.length = 0
    chatStub.approvals.length = 0
    chatStub.okf.length = 0
    chatStub.script = null
    chatStub.shared = { shared: false, sharedSaved: false, secretError: null }
    chatStub.stops = 0
    chatStub.resets = 0
    chatStub.warms = 0
    serverStub.view = serverStub.fresh()
    serverStub.calls.length = 0
    // The window asks the desktop for its colour scheme; jsdom has no `matchMedia`, so an unstubbed call is an
    // unhandled error after the test finished — which Vitest counts as a failed run over passing tests.
    media.reset()
    ;(window as unknown as { matchMedia: unknown }).matchMedia = () => media
  })

  it('explains how to launch Jott in a plain browser without invoking desktop commands', async () => {
    isTauri.mockReturnValueOnce(false)
    await start()

    expect(commands).toEqual([])
    expect(document.getElementById('boot')).toBeNull()
    expect(document.body.textContent).toContain('npm run tauri dev')
    expect(document.body.textContent).toContain('npm run ui')
  })

  it('shows the empty state and takes the startup skeleton away', async () => {
    const { errors } = await start()

    // The skeleton is what a person sees while the bundle loads. Once there is a real window behind it, it
    // has to go — a leftover overlay is its own kind of white screen.
    expect(document.getElementById('boot')).toBeNull()

    const text = document.body.textContent ?? ''
    expect(text).toContain('Open a folder')
    expect(document.querySelector('[data-testid="no-note"]'), 'the empty pane says what to do').not.toBeNull()
    expect(errors).toEqual([])
  })

  it('catches the tree up when a pass finishes', async () => {
    // Reported from Windows: the status line said "completed" while every dot still said "waiting for the
    // index". The tree is a snapshot of the stamps as they were when it was listed, so a finished pass has to
    // ask for it again or the two halves of one window tell different stories.
    scenario.current = 'vault'
    await start()

    // Read the rows' own markers rather than the whole window: the key under the tree names every state on
    // purpose, and a body-text check cannot tell a legend from a claim about somebody's note.
    const markerWords = () =>
      [...document.querySelectorAll('.tree .marker')].map((el) => el.getAttribute('title') ?? '').join(' ')

    expect(markerWords()).toContain('not indexed yet')

    scenario.current = 'indexed'
    ingest({ indexed: { ...scanReport, elapsed_ms: 412 } })

    await vi.waitFor(() => expect(markerWords()).not.toContain('not indexed yet'))
    expect(document.querySelector('.tree .marker[title^="embedded"]'), 'the marker should say embedded by now').not.toBeNull()
    expect(commands).toContain('list_vault')
  })

  it('keeps the caret after what was typed, so the next letter adds to the query', async () => {
    scenario.current = 'vault'
    await start()

    const box = searchBox()
    box.value = 'fi'
    box.setSelectionRange(2, 2)
    box.dispatchEvent(new Event('input', { bubbles: true }))
    mounted?.flush()

    expect(box.selectionStart).toBe(2)
    expect(box.selectionEnd).toBe(2)
  })

  it('marks the words it searched for in each hit', async () => {
    // np sends a snippet and no offsets, so the window finds the words itself (§18.11). What it marks here has
    // to be what it marks when the note opens — one module answers both, and this is the visible half.
    scenario.current = 'vault'
    await start()

    const box = searchBox()
    box.value = 'kumquat'
    box.dispatchEvent(new Event('input', { bubbles: true }))

    await vi.waitFor(() => expect(document.querySelector('.hit-snippet mark')).not.toBeNull(), { timeout: 2000 })
    expect(document.querySelector('.hit-snippet mark')!.textContent).toBe('kumquat')
    expect(document.body.textContent ?? '').toContain('tree in the corner')
  })

  it('drops an answer that arrived after a newer one', async () => {
    // Three keystrokes are three requests, and np may answer them out of order. The list must end up showing what
    // was typed last — otherwise the box looks like it is ignoring you, which is what this read as in the field.
    scenario.current = 'vault'
    slowSearch.on = true
    try {
      await start()
      const box = searchBox()
      box.value = 'kumquat'
      box.dispatchEvent(new Event('input', { bubbles: true }))
      // Long enough for the debounce to fire and the slow request to be in flight — not long enough for it to answer.
      await new Promise((resolve) => setTimeout(resolve, 300))
      box.value = 'kumquats'
      box.dispatchEvent(new Event('input', { bubbles: true }))

      await vi.waitFor(() => expect(document.querySelector('.hit-path')?.getAttribute('data-path')).toBe('inbox.md'), { timeout: 2000 })
      // The slow one answers at ~650 ms, after the newer answer is already on screen; it must not land.
      await new Promise((resolve) => setTimeout(resolve, 600))
      expect(document.body.textContent ?? '').not.toContain('stale.md')
      expect(document.querySelector('.hit-path')!.getAttribute('data-path')).toBe('inbox.md')
    } finally {
      slowSearch.on = false
    }
  })

  it('says the folder is not indexed rather than that nothing matched', async () => {
    scenario.current = 'vault'
    await start()
    const box = searchBox()
    // The stub answers with an empty list for a query nobody has typed in this test run.
    box.value = 'zzznothing'
    box.dispatchEvent(new Event('input', { bubbles: true }))

    await vi.waitFor(() => expect(document.querySelector('.results .none')).not.toBeNull(), { timeout: 2000 })
    // The vault fixture has one note at state `Waiting`: the honest sentence is "not indexed yet", not "no matches".
    expect(document.querySelector('.results .none')!.textContent).toContain('not indexed yet')
  })

  it('lists the folder once for a pass, not once per event', async () => {
    // Every finished half-pass asks for the tree again, and one pass fires several events. A re-list is a walk
    // of the whole folder — hashing every note in it — so three events meant three walks inside a few hundred
    // milliseconds of each other, on the machine where that is the difference between a snappy window and a
    // stuttery one.
    scenario.current = 'vault'
    await start()
    const before = commands.filter((c) => c === 'list_vault').length

    ingest({ indexed: { ...scanReport } })
    ingest({ working: { phase: 'embedding', done: 1, total: 3, memberIndex: null, memberCount: null } })
    ingest({ embedded: { ...embedReport } })

    await vi.waitFor(() => expect(commands.filter((c) => c === 'list_vault').length).toBeGreaterThan(before))
    expect(commands.filter((c) => c === 'list_vault').length).toBe(before + 1)
  })

  it('does not ask np about embeddings when nothing is waiting for them', async () => {
    // The offer needs a `models.list`, and asking means starting the second np connection. Nothing that is
    // merely *loading a folder* should cost 8 MB of idle model-fetcher.
    scenario.current = 'indexed'
    await start()
    // A second run comes back to its folder by itself, so the listing arrives through `open_vault`.
    await vi.waitFor(() => expect(commands).toContain('open_vault'))
    expect(commands).not.toContain('embeddings_offer')
  })

  /** Press Download on Settings → Models' embedding row, opening the panel first when it is not up. */
  async function downloadEmbeddingModel() {
    if (!document.querySelector('[data-testid="settings"]')) {
      ;(document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement).click()
    }
    // One section at a time: the download lives in Local models.
    const nav = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="settings-nav-models"]') as HTMLButtonElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })
    nav.click()
    const button = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="model-embedding-download"]') as HTMLButtonElement | null
      expect(el, 'the Models section offers the download').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    button.click()
    await vi.waitFor(() => expect(commands).toContain('download_embedding_model'), { timeout: 2000 })
  }

  /** Close Settings, so what is asserted next is the window behind it rather than the panel's own lines. */
  function closeSettings() {
    ;(document.querySelector('[data-testid="close-settings"]') as HTMLButtonElement | null)?.click()
    mounted?.flush()
  }

  it('offers to set embeddings up when notes are indexed but have no vectors', async () => {
    // The state a tester reached in 0.0.7 and read as broken: everything indexed, nothing embedded, search
    // keyword-only, and no way in the window to change any of it. "Stay keyword-only" answers the moment, not
    // the year — so the offer has to be findable again, and pressing it has to say what it will download.
    scenario.current = 'needs-embedding'
    confirmed.current = true
    const { errors } = await start()


    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('indexed but not embedded'))
    const button = [...document.querySelectorAll('button')].find((b) => b.textContent === 'Set up embeddings')
    expect(button, 'the offer line has no way to take it up').not.toBeNull()

    button!.dispatchEvent(new MouseEvent('click', { bubbles: true }))

    // The offer leads to the Models section; nothing downloads until its button is pressed there.
    await vi.waitFor(() => expect(document.querySelector('[data-testid="settings-models"]')).not.toBeNull(), { timeout: 2000 })
    expect(commands).not.toContain('set_consent')
    await downloadEmbeddingModel()
    await vi.waitFor(() => expect(commands).toContain('set_consent'))
    expect(commands).toContain('embeddings_offer')
    // Granting is not a note in a diary: the vault goes through the pass straight away.
    await vi.waitFor(() => expect(commands).toContain('ingest_all'), { timeout: 2000 })
    expect(errors).toEqual([])
  })

  it('comes back to the folder it had, and shows what the walk reported', async () => {
    scenario.current = 'vault'
    const { errors } = await start()

    // §9: the last vault reopens by itself, warnings and all.
    await vi.waitFor(() => expect(document.querySelector('.tree button[data-rel="inbox.md"]')).not.toBeNull())
    const text = document.body.textContent ?? ''
    expect(commands).toContain('open_vault')
    expect(text).toContain('One folder could not be read.')
    // np's own catalogue is in the tree and greyed, never editable — here, at least, it is a row.
    expect(text).toContain('INDEX.md')
    expect(errors).toEqual([])
  })

  it('answers \"which np is this running\" without leaving the window', async () => {
    // This section exists because that question used to require a conversation with whoever reported a problem. It
    // lives in Settings now, reached from the folder menu or the palette.
    const { errors } = await start()

    ;(document.querySelector('[data-testid="vault-menu"]') as HTMLButtonElement).click()
    mounted?.flush()
    const item = [...document.querySelectorAll('[role="menuitem"]')].find((b) => b.textContent?.trim() === 'About Jott')
    expect(item, 'the folder menu has a way to About').not.toBeUndefined()
    ;(item as HTMLButtonElement).click()

    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain(NP_STUB_VERSION))
    expect(document.querySelector('[data-testid="about"]'), 'About is a section of Settings').not.toBeNull()
    const text = document.body.textContent ?? ''
    expect(text).toContain('C:\\Program Files\\Jott\\np\\np.exe')
    expect(text).toContain('bundled')
    expect(text).toContain('jott.jsonl')

    // The section is also the way into the drawer: whoever opens About opened it because something is wrong.
    const diag = [...document.querySelectorAll('[data-testid="about"] button')].find((b) => b.textContent?.trim() === 'Diagnostics')
    expect(diag, 'the About section has no way into the diagnostics drawer').not.toBeUndefined()
    diag!.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('What Jott is doing'))

    // One thing on screen at a time: Settings goes as the drawer arrives, so nothing dims the rows being read.
    expect(document.querySelector('[data-testid="settings"]')).toBeNull()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').not.toContain('What Jott is doing'))
    expect(errors).toEqual([])
  })

  it('keeps About open when a click lands inside it', async () => {
    // A click inside the panel must not count as a click on the scrim behind it: *Copy details*, a link and the
    // Diagnostics button each have a job to do first. Only a click that lands on the scrim means "out".
    const { errors } = await start()
    runCommand('about')
    await vi.waitFor(() => expect(document.querySelector('[data-testid="about"]')).not.toBeNull())

    const panel = () => document.querySelector('[data-testid="settings"]')
    ;(document.querySelector('[data-testid="about"]') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 30))
    expect(panel(), 'a click inside the panel dismissed it').not.toBeNull()

    const copy = [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Copy details')!
    copy.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 30))
    expect(panel(), 'Copy details dismissed the panel it was standing in').not.toBeNull()

    ;(document.querySelector('.settings-scrim') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(panel()).toBeNull())
    expect(errors).toEqual([])
  })

  it('puts the grab strip where the line you can see is', async () => {
    // A claim about what the stylesheet says. What prompted it was measured in the browser — with the drawer's own top
    // padding above it, the strip began a few pixels *below* the border it belongs to, so aiming at the line you can
    // see landed in the note pane and dragged a text selection instead — but jsdom computes no layout, so all this can
    // hold is the two rules that put the strip flush with the edge.
    const sheet = readFileSync(join(process.cwd(), 'src', 'lib', 'Diagnostics.svelte'), 'utf8')
    expect(rule(sheet, '.drawer')).toContain('padding: 0 0.9rem 0.8rem')
    expect(rule(sheet, '.splitter')).not.toMatch(/margin: -/)
  })

  it('does not draw a ring around the whole drawer when it opens itself', async () => {
    // The drawer focuses itself on open so Escape and Tab land inside it, and `app.css` gives every `:focus-visible`
    // element a 2 px ink outline. On an element with `tabindex="-1"` — never a tab stop, only ever focused by our own
    // code — that is a black line across the full width of the window at the moment somebody opens the one screen they
    // are trying to read. A claim about what the stylesheet says: jsdom shows no focus ring.
    const sheet = readFileSync(join(process.cwd(), 'src', 'lib', 'Diagnostics.svelte'), 'utf8')
    expect(rule(sheet, '.drawer:focus-visible')).toContain('outline: none')
  })

  it('lets you set the sidebar width from the keyboard', async () => {
    // The column used to be `minmax(19rem, 26rem)`: right as a limit, wrong as a decision made once for every window.
    // The handle is tested by key rather than by drag because jsdom has no layout engine — the arithmetic it drives
    // is pinned in `layoutSize.test.ts`, and this is the part that says the window answers the key at all.
    const { errors } = await start()

    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement | null
    expect(handle, 'the window has no way to resize the sidebar').not.toBeNull()
    expect(handle!.getAttribute('role')).toBe('separator')
    expect(handle!.getAttribute('aria-orientation')).toBe('vertical')
    expect(handle!.getAttribute('tabindex')).toBe('0')
    expect(handle!.getAttribute('aria-valuenow')).toBe('248')

    handle!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    await vi.waitFor(() => expect(handle!.getAttribute('aria-valuenow')).toBe('264'))
    expect(document.querySelector('main.window')!.getAttribute('style') ?? '').toContain('--side: 264px')
    expect(localStorage.getItem(SIDE_KEY)).toBe('264')

    // Shift is the coarse step: 16 px at a time is precise and slow, and nobody drags back for a whole row.
    handle!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(handle!.getAttribute('aria-valuenow')).toBe('216'))

    handle!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true }))
    await vi.waitFor(() => expect(handle!.getAttribute('aria-valuenow')).toBe('248'))
    expect(localStorage.getItem(SIDE_KEY)).toBe('248')
    expect(errors).toEqual([])
  })

  it('clamps a remembered sidebar width to the window it landed in', async () => {
    // A width dragged on a 27" monitor arriving on a laptop must leave the note pane readable — and must survive the
    // clamp, so the desktop still gets its 900 px back tomorrow.
    localStorage.setItem(SIDE_KEY, '900')
    const { errors } = await start()

    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement
    // jsdom's window is 1024 px wide, and 45 % of that is 460.
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('460'))
    expect(document.querySelector('main.window')!.getAttribute('style') ?? '').toContain('--side: 460px')
    expect(localStorage.getItem(SIDE_KEY)).toBe('900')
    expect(errors).toEqual([])
  })

  it('moves the column while the pointer is down and stops when it is released', async () => {
    // jsdom has no `PointerEvent`, so these are `MouseEvent`s under the pointer names — which is all a listener sees.
    const { errors } = await start()
    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement

    // jsdom's window is 1024 px wide, so the ceiling here is 460 px: every figure below stays inside it deliberately,
    // because a test that measured a clamp would be testing `layoutSize.ts` for the second time.
    // `buttons: 1` because that is what a real drag reports; a move with no button held is a different case and has
    // its own test below ("stops dragging when the release never arrives").
    handle.dispatchEvent(new MouseEvent('pointerdown', { clientX: 300, buttons: 1, bubbles: true }))
    handle.dispatchEvent(new MouseEvent('pointermove', { clientX: 400, buttons: 1, bubbles: true }))
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('400'))
    // Nothing is written mid-drag. A drag in progress is not yet a decision, and a webview's storage should not take
    // one write per pixel of the way there.
    expect(localStorage.getItem(SIDE_KEY)).toBeNull()

    handle.dispatchEvent(new MouseEvent('pointerup', { clientX: 400, bubbles: true }))
    await vi.waitFor(() => expect(localStorage.getItem(SIDE_KEY)).toBe('400'))
    // A pointer that keeps travelling after the button came up — released outside the window, or over the note pane —
    // must not keep dragging somebody's layout with it.
    handle.dispatchEvent(new MouseEvent('pointermove', { clientX: 440, bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(localStorage.getItem(SIDE_KEY)).toBe('400')
    expect(handle.getAttribute('aria-valuenow')).toBe('400')
    expect(errors).toEqual([])
  })

  it('leaves the arrow keys to whatever is being typed in', async () => {
    // The handle answers arrows; the window does not. A global arrow listener would move the columns every time
    // somebody read through a sentence with the caret.
    const { errors } = await start()
    const box = searchBox()
    box.focus()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 50))

    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement
    expect(handle.getAttribute('aria-valuenow')).toBe('248')
    expect(localStorage.getItem(SIDE_KEY)).toBeNull()
    expect(errors).toEqual([])
  })

  it('keeps the handle visible where hover does not exist', async () => {
    // A claim about what the stylesheet says, not about what a screen shows: jsdom computes no layout and no forced
    // colours, so this can only hold the rule to account. It is here because an invisible handle is a feature nobody
    // finds, and the tint that makes it findable on hover is a colour — which forced-colours mode throws away.
    // Read from the working tree rather than from `import.meta.url`: under a jsdom test file that URL is served over
    // http, and `fileURLToPath` refuses it — which is why this one line spells the path out.
    const app = readFileSync(join(process.cwd(), 'src', 'App.svelte'), 'utf8')
    const at = app.indexOf('@media (forced-colors: active)')
    expect(at, 'the window has no forced-colours rules').not.toBe(-1)
    const block = app.slice(at)
    expect(block).toContain('.splitter')
    expect(block).toContain('border-color: CanvasText')
  })

  it('shows what the backend has been doing, without a second window', async () => {
    // The reason this exists: "the save hung" used to mean reading a JSONL file in a text editor at 11pm.
    scenario.current = 'vault'
    const { errors } = await start()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'd', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('What Jott is doing'))
    const text = document.body.textContent ?? ''
    expect(commands).toContain('diagnostics')
    // The np file, the log with its size, and the one request this run made.
    expect(text).toContain('D:\\Jott\\np\\np.exe')
    expect(text).toContain('jott.jsonl')
    expect(text).toContain('4.0 KiB')
    expect(text).toContain('scan · applied · 12 ms')
    // §4's promise, said out loud where the rows are: no note text in here.
    expect(text).toContain('Nothing you have typed appears here')

    // A row that arrives while the drawer is open shows up without reopening it.
    handlers.get('trace://row')?.({
      atMs: Date.now(),
      kind: 'request',
      method: 'embed',
      outcome: 'fault',
      elapsedMs: null,
      detail: 'np said the index is locked by another process',
    })
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('embed · fault'))
    expect(document.body.textContent ?? '').toContain('np said the index is locked by another process')

    // Escape closes it, and Ctrl+Shift+D again closes it too — one key for opening should be one for shutting.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').not.toContain('What Jott is doing'))

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'D', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('What Jott is doing'))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'd', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').not.toContain('What Jott is doing'))

    expect(errors).toEqual([])
  })

  it('gives the diagnostics drawer the window width, and the status line its floor back', async () => {
    // The drawer was designed as a strip across the whole window. `.drawer` carried no `grid-column`, so grid
    // auto-placement parked it in row 3, column 1: about 364 px wide under the sidebar, dead space to its right, and
    // the status line pushed up above it. jsdom computes no layout, so this pins the two facts that produce the shape:
    // which grid areas the elements are told to take, and the order they arrive in.
    scenario.current = 'vault'
    const { errors } = await start()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'd', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="diagnostics-drawer"]')).not.toBeNull())

    const drawer = document.querySelector('[data-testid="diagnostics-drawer"]') as HTMLElement
    const page = document.querySelector('.middle') as HTMLElement
    // The drawer comes after the page, so it takes the window's last row, under everything that reads and writes.
    expect(page.compareDocumentPosition(drawer) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()

    // A claim about what the stylesheet says, not about what a screen shows: the drawer spans every column, and
    // neither it nor its activity list caps its own height any more — Task 4 gives it a height on purpose. Read as
    // rules rather than as whole-file text, because a comment explaining what used to be there is not a cap.
    const sheet = readFileSync(join(process.cwd(), 'src', 'lib', 'Diagnostics.svelte'), 'utf8')
    expect(rule(sheet, '.drawer')).toContain('grid-column: 1 / -1')
    expect(rule(sheet, '.drawer')).not.toContain('max-height')
    expect(rule(sheet, '.activity')).not.toContain('max-height')
    expect(errors).toEqual([])
  })

  /** Open the diagnostics drawer and hand back its root, waiting for the snapshot to arrive. */
  async function openDrawer(): Promise<HTMLElement> {
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'd', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="diagnostics-drawer"]')).not.toBeNull())
    return document.querySelector('[data-testid="diagnostics-drawer"]') as HTMLElement
  }

  it('lets you set the drawer height from the keyboard', async () => {
    // The drawer used to cap itself twice: `45vh` on itself and `22vh` on its activity list. Whatever a person wanted,
    // the rows they needed were below the fold. Now the height is theirs, and this is the half of it that does not
    // need a pointer.
    scenario.current = 'vault'
    const { errors } = await start()
    const drawer = await openDrawer()

    const handle = document.querySelector('[data-testid="drawer-splitter"]') as HTMLElement
    expect(handle, 'the drawer has no way to resize it').not.toBeNull()
    expect(handle.getAttribute('role')).toBe('separator')
    expect(handle.getAttribute('aria-orientation')).toBe('horizontal')
    expect(handle.getAttribute('aria-valuenow')).toBe('320')

    handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }))
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('336'))
    expect(drawer.getAttribute('style') ?? '').toContain('height: 336px')
    expect(localStorage.getItem(DRAWER_KEY)).toBe('336')

    handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('288'))

    handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true }))
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('320'))
    expect(localStorage.getItem(DRAWER_KEY)).toBe('320')
    expect(errors).toEqual([])
  })

  it('clamps a remembered drawer height to the window it landed in', async () => {
    // jsdom's window is 768 px tall, so the ceiling is 537 — and, as with the sidebar, the memory itself stays.
    localStorage.setItem(DRAWER_KEY, '900')
    scenario.current = 'vault'
    const { errors } = await start()
    const drawer = await openDrawer()

    await vi.waitFor(() => expect(drawer.getAttribute('style') ?? '').toContain('height: 537px'))
    expect(localStorage.getItem(DRAWER_KEY)).toBe('900')
    expect(errors).toEqual([])
  })

  it('leaves the note pane something to live in when the window is short', async () => {
    // A drawer that takes the whole window debugs nothing: the activity worth reading is happening in the note behind
    // it. In a 400 px window that means 200 px of drawer, not the remembered 900 and not the 320 default.
    const realHeight = window.innerHeight
    Object.defineProperty(window, 'innerHeight', { value: 400, configurable: true })
    try {
      localStorage.setItem(DRAWER_KEY, '900')
      scenario.current = 'vault'
      const { errors } = await start()
      const drawer = await openDrawer()

      expect(drawer.getAttribute('style') ?? '').toContain('height: 200px')
      expect(localStorage.getItem(DRAWER_KEY)).toBe('900')
      expect(errors).toEqual([])
    } finally {
      // Restored whatever the assertions did: every later test in this file mounts a 768 px window.
      Object.defineProperty(window, 'innerHeight', { value: realHeight, configurable: true })
    }
  })

  it('re-clamps the drawer when the window changes shape, without forgetting the height', async () => {
    // Undocking from a 27" monitor is the ordinary way into this: the drawer opened at 537 px in a 768 px window and
    // the window is now 400 px tall. Without a re-clamp the note pane collapses and the status strip leaves the bottom
    // edge — the exact failure the ceiling exists to prevent, reached by resizing rather than by loading.
    localStorage.setItem(DRAWER_KEY, '900')
    scenario.current = 'vault'
    const { errors } = await start()
    const drawer = await openDrawer()
    await vi.waitFor(() => expect(drawer.getAttribute('style') ?? '').toContain('height: 537px'))

    const realHeight = window.innerHeight
    Object.defineProperty(window, 'innerHeight', { value: 400, configurable: true })
    try {
      window.dispatchEvent(new Event('resize'))
      await vi.waitFor(() => expect(drawer.getAttribute('style') ?? '').toContain('height: 200px'))
      // The memory is the desk's; the clamp is this window's. Rewriting it here is how a laptop quietly forgets the
      // height chosen on the monitor it was docked to.
      expect(localStorage.getItem(DRAWER_KEY)).toBe('900')
    } finally {
      Object.defineProperty(window, 'innerHeight', { value: realHeight, configurable: true })
    }
    expect(errors).toEqual([])
  })

  it('re-clamps the sidebar when the window narrows, and says so to the keyboard', async () => {
    localStorage.setItem(SIDE_KEY, '900')
    const { errors } = await start()
    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('460'))

    const realWidth = window.innerWidth
    Object.defineProperty(window, 'innerWidth', { value: 820, configurable: true })
    try {
      window.dispatchEvent(new Event('resize'))
      await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('369'))
      // The announced ceiling has to move with the window too: `innerWidth` is not reactive, so an attribute read
      // straight off it would keep telling a screen reader about a width this window cannot hold.
      expect(handle.getAttribute('aria-valuemax')).toBe('369')
      expect(localStorage.getItem(SIDE_KEY)).toBe('900')
    } finally {
      Object.defineProperty(window, 'innerWidth', { value: realWidth, configurable: true })
    }
    expect(errors).toEqual([])
  })

  it('ignores a right-button press on the handle', async () => {
    // `pointerdown` fires for every button. Without a guard, opening the context menu over the strip resized the
    // column — a width change nobody asked for, delivered by the gesture that means "leave this alone".
    const { errors } = await start()
    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement

    handle.dispatchEvent(new MouseEvent('pointerdown', { clientX: 400, button: 2, buttons: 2, bubbles: true }))
    handle.dispatchEvent(new MouseEvent('pointermove', { clientX: 420, buttons: 2, bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 50))

    expect(handle.getAttribute('aria-valuenow')).toBe('248')
    expect(localStorage.getItem(SIDE_KEY)).toBeNull()
    expect(errors).toEqual([])
  })

  it('stops dragging when the release never arrives', async () => {
    // Pointer capture is best effort — the code allows for a webview that refuses it. If the button comes up somewhere
    // else and nothing notices, the window stays in `user-select: none` with a handle that resizes on plain hover.
    const { errors } = await start()
    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement

    handle.dispatchEvent(new MouseEvent('pointerdown', { clientX: 300, buttons: 1, bubbles: true }))
    handle.dispatchEvent(new MouseEvent('pointermove', { clientX: 400, buttons: 1, bubbles: true }))
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('400'))

    // No `pointerup` follows. The next move simply reports that no button is held.
    handle.dispatchEvent(new MouseEvent('pointermove', { clientX: 440, buttons: 0, bubbles: true }))
    await vi.waitFor(() => expect(localStorage.getItem(SIDE_KEY)).toBe('400'))

    // And a later move with a button down must not resurrect the abandoned drag.
    handle.dispatchEvent(new MouseEvent('pointermove', { clientX: 440, buttons: 1, bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(handle.getAttribute('aria-valuenow')).toBe('400')
    expect(errors).toEqual([])
  })

  it('keeps what a cancelled drag reached', async () => {
    // A context menu or a lost window cancels the pointer instead of releasing it. The width you dragged to is still
    // the width you wanted, and the cursor must come out of resize mode either way.
    const { errors } = await start()
    const handle = document.querySelector('[data-testid="sidebar-splitter"]') as HTMLElement

    handle.dispatchEvent(new MouseEvent('pointerdown', { clientX: 300, buttons: 1, bubbles: true }))
    handle.dispatchEvent(new MouseEvent('pointermove', { clientX: 380, buttons: 1, bubbles: true }))
    handle.dispatchEvent(new MouseEvent('pointercancel', { clientX: 380, bubbles: true }))

    await vi.waitFor(() => expect(localStorage.getItem(SIDE_KEY)).toBe('380'))
    expect(handle.getAttribute('aria-valuenow')).toBe('380')
    expect(errors).toEqual([])
  })

  it('returns the drawer to its default height on double-click', async () => {
    // The tooltip promises it, so something has to do it. (The promise was also unreachable while pressing the edge
    // jumped the strip out from under the pointer — see `drawerHeightFromDrag`.)
    scenario.current = 'vault'
    const { errors } = await start()
    await openDrawer()
    const handle = document.querySelector('[data-testid="drawer-splitter"]') as HTMLElement

    handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }))
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('336'))

    handle.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    await vi.waitFor(() => expect(handle.getAttribute('aria-valuenow')).toBe('320'))
    expect(localStorage.getItem(DRAWER_KEY)).toBe('320')
    expect(errors).toEqual([])
  })

  it('keeps the copy-it-yourself fallback inside the part that scrolls', async () => {
    // The drawer clips its own overflow and only `.body` scrolls. The clipboard-refused textarea sat after the footer,
    // so at a short drawer height the one text you were meant to copy could not be reached at all — jsdom cannot see
    // the clipping, but it can see which box the textarea ended up in.
    scenario.current = 'vault'
    const { errors } = await start()
    await openDrawer()

    const copy = [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Copy details')!
    copy.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.body textarea')).not.toBeNull())
    expect(errors).toEqual([])
  })

  it('tells both handles to leave a finger drag alone', () => {
    // A claim about what the two stylesheets say, not about what a screen shows. Without `touch-action: none`,
    // Chromium and WebView2 claim a finger drag as a pan gesture, suppress the moves and fire `pointercancel` — so on
    // a touch laptop the handle jumps, then stops following, and keeps whatever it jumped to.
    for (const rel of [['App.svelte'], ['lib', 'Diagnostics.svelte']]) {
      const sheet = readFileSync(join(process.cwd(), 'src', ...rel), 'utf8')
      expect(rule(sheet, '.splitter'), rel.join('/')).toContain('touch-action: none')
    }
  })

  it('offers only what can be done to the row that was right-clicked', async () => {
    // `create_folder` and `move_entry` have been wired commands since Task 8 and nothing in the window ever called
    // them: the features existed and were unreachable. The menu is how they stop being so.
    scenario.current = 'vault'
    await start()

    const row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 40, clientY: 90 }))

    let items: string[] = []
    await vi.waitFor(() => {
      items = [...document.querySelectorAll('.row-menu [role="menuitem"]')].map((item) => item.textContent?.trim() ?? '')
      expect(items.length).toBeGreaterThan(0)
    })
    expect(items).toEqual(['Rename  (F2)', 'Move to…', 'Move to trash  (Delete)'])

    ;(document.querySelector('.row-menu button') as HTMLElement).click()
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('Rename to'))
  })

  it('makes a folder where the keyboard said to', async () => {
    scenario.current = 'vault'
    commands.length = 0
    await start()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'n', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('New folder'))

    const field = document.querySelector('#rel') as HTMLInputElement
    field.value = 'reading'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('form.ask') as HTMLFormElement).dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))

    await vi.waitFor(() => expect(commands).toContain('create_folder'))
  })

  it('answers Ctrl+F and Ctrl+S wherever focus is', async () => {
    scenario.current = 'vault'
    await start()

    const box = searchBox()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true, bubbles: true }))
    expect(document.activeElement).toBe(box)

    // Ctrl+S is the key people press. Whether the buffer then needs writing is the editor's call (§11's saveState);
    // the window's job is to take the key and hand it in rather than let the browser try to save the page.
    const event = new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true, cancelable: true })
    window.dispatchEvent(event)
    expect(event.defaultPrevented).toBe(true)
  })

  it('reopens a folder from the recents list', async () => {
    // The registry has kept recent folders since Task 6; the folder menu above the tree lists them.
    scenario.current = 'vault'
    extraRecent.current = 'D:\\other'
    commands.length = 0
    try {
      await start()
      ;(document.querySelector('[data-testid="vault-menu"]') as HTMLButtonElement).click()
      mounted?.flush()
      expect([...document.querySelectorAll('[data-testid="recent-folder"]')].map((b) => b.textContent?.trim())).toContain('other')
      openRecentFolder('D:\\other')
      await vi.waitFor(() => expect(commands.filter((cmd) => cmd === 'open_vault').length).toBeGreaterThan(1))
    } finally {
      extraRecent.current = null
    }
  })

  it('does not rename the selection while somebody is typing in the editor', async () => {
    // F2 and Delete belong to the tree — until focus is inside text, where they mean "type this". Without the
    // guard, one keystroke in a note can throw the file away.
    scenario.current = 'vault'
    await start()

    const row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
    row.click()
    // The editor's own surface, not any element the shell always draws: `.editor` exists before a note is open,
    // and waiting on it says nothing.
    await vi.waitFor(() => expect(document.querySelector('[contenteditable="true"]')).not.toBeNull())

    const typing = document.querySelector('[contenteditable="true"]') ?? (searchBox() as Element)
    typing.dispatchEvent(new KeyboardEvent('keydown', { key: 'Delete', bubbles: true }))
    expect(document.body.textContent ?? '').not.toContain('Move ')// no trash prompt raised

    // And from the tree, where the key does belong, it asks before trashing anything.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Delete', bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('to the trash?'))
  })

  it('takes np’s word over its own guess about the index', async () => {
    // note-processor#5, fixed in 0.4.0: `indexed` settles which kind of empty list this is. The fixture's tree has a
    // note still waiting — Jott's old inference would have said "not indexed yet" — while np answers that the folder
    // *is* indexed and simply did not match. np's fact wins, because it looked.
    scenario.current = 'vault'
    searchSays.indexed = true
    try {
      await start()
      const box = searchBox()
      box.value = 'zzznothing'
      box.dispatchEvent(new Event('input', { bubbles: true }))

      await vi.waitFor(() => expect(document.querySelector('.results .none')).not.toBeNull(), { timeout: 2000 })
      const sentence = document.querySelector('.results .none')!.textContent ?? ''
      expect(sentence).toContain('Nothing matched')
      expect(sentence).not.toContain('not indexed yet')
    } finally {
      searchSays.indexed = null
    }
  })

  it('says which half of the search ran', async () => {
    // The stub answers with keywords only. Until 0.4.0 the only word available was `mode`, and it said `hybrid`
    // for exactly this answer, so the header would have promised meanings that were never looked for.
    scenario.current = 'vault'
    await start()
    const box = searchBox()
    box.value = 'kestrel'
    box.dispatchEvent(new Event('input', { bubbles: true }))

    await vi.waitFor(() => expect(document.querySelector('.hit-path')).not.toBeNull(), { timeout: 2000 })
    expect(document.querySelector('.results')!.textContent).toContain('words only')
  })

  it('explains a consent answer note-processor could not act on', async () => {
    // The report this answers: "Allow the download" pressed, then one line — `keyword-only: embeddings.provider is
    // not set` — that read as if the answer had been refused.
    incompleteSettings.current = true
    scenario.current = 'vault'
    await start()

    ingest({ disabled: { key: 'embeddings.provider', modelId: null, hint: null } })
    const card = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="consent-card"]')
      expect(el, 'a settings gap after consent gets an explanation, not a state token').not.toBeNull()
      return el as HTMLElement
    }, { timeout: 2000 })

    // What the card is for now: one sentence in ordinary words and the button that acts. A tester counted what used
    // to be here — key names, a TOML block to paste, Copy, Try again, an issue link and its bare URL — and asked
    // which of it was for an average user. None of it was.
    expect(card.textContent).toContain('You allowed downloads')
    const allow = card.querySelector('[data-testid="consent-allow"]') as HTMLButtonElement | null
    expect(allow, 'the way to fix it is on the card, not two dialogs away').not.toBeNull()
    expect(card.querySelector('.settings'), 'no block of TOML to retype by hand').toBeNull()
    expect(card.textContent).not.toContain('github.com')

    commands.length = 0
    allow!.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await downloadEmbeddingModel()
    await vi.waitFor(() => expect(commands).toContain('set_consent'), { timeout: 2000 })
    await vi.waitFor(() => expect(commands, 'a finished download starts the pass, not the next save').toContain('ingest_all'), {
      timeout: 2000,
    })

    // And the technical reading is one click away rather than gone: Settings still names the key and the line.
    ;(document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="settings-nav-models"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('[data-testid="settings-nav-models"]') as HTMLButtonElement).click()
    const panel = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="settings-embeddings"]')
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(panel.textContent).toContain('models.auto_fetch = true')
    expect(document.querySelector('[data-testid="copy-embeddings"]'), 'the copy affordance moved here').not.toBeNull()
  })

  it('shows the card for a refusal alone', async () => {
    // Measured against np 0.4.0: an engine named with no model is answered with a *fault*
    // (`-32000 … needs embeddings.model to name an installed model`), which reaches the window as `refused`, not
    // `disabled`. Reading the settings only on `disabled` left this state with the same one opaque sentence 0.0.13
    // showed — one of the two states the release notes promise a card for.
    const sentence = 'configuration error: config io: embeddings.provider = "local-model" needs embeddings.model to name an installed model; none is set'
    incompleteSettings.current = true
    scenario.current = 'vault'
    await start()

    ingest({ refused: { message: sentence } })

    const card = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="consent-card"]')
      expect(el, 'np said embedding cannot run; that is enough to read its settings').not.toBeNull()
      return el as HTMLElement
    }, { timeout: 2000 })
    expect(card.textContent).toContain(sentence)
    // np's own sentence leads, and the card offers the one action. The lines it would have pasted are not on the
    // face of the window: since 0.5.x a press writes them through the pipe (note-processor#7).
    expect(card.querySelector('[data-testid="consent-allow"]')).not.toBeNull()
    expect(card.textContent).not.toContain('model = "embeddinggemma-2"')
  })

  it('quotes note-processor’s own refusal on the card, unchanged', async () => {
    // The odd quoting is the point: this is np's sentence, so the window shows np's sentence.
    const sentence = 'configuration error: config io: embeddings.provider = "local-model" needs embeddings.model to name an installed model; none is set'
    incompleteSettings.current = true
    scenario.current = 'vault'
    await start()

    ingest({ refused: { message: sentence } })
    ingest({ disabled: { key: 'embeddings.model', modelId: null, hint: null } })

    const card = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="consent-card"]')
      expect(el).not.toBeNull()
      return el as HTMLElement
    }, { timeout: 2000 })
    expect(card.textContent).toContain(sentence)
  })

  it('keeps quiet when note-processor is ready to embed', async () => {
    scenario.current = 'vault'
    await start()

    ingest({ disabled: { key: 'embeddings.model', modelId: null, hint: null } })
    await new Promise((resolve) => setTimeout(resolve, 120))
    // Ready to embed is not a story worth telling: no card, no lecture about settings nobody asked about.
    expect(document.querySelector('[data-testid="consent-card"]')).toBeNull()
  })

  it('announces a model that arrived, and only when one did', async () => {
    scenario.current = 'vault'
    await start()

    // An ordinary embed run downloaded nothing, so there is nothing to announce (§18.12: no invented facts).
    ingest({ embedded: { ...embedReport } })
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(document.querySelector('[data-testid="model-ready"]')).toBeNull()

    ingest({ embedded: { ...embedReport, fetched: { id: 'embeddinggemma-2', bytesTotal: 309_855_456 } } })
    const banner = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="model-ready"]')
      expect(el, 'a finished download is worth a line that stays').not.toBeNull()
      return el as HTMLElement
    }, { timeout: 2000 })
    expect(banner.textContent).toContain('model ready')
    expect(banner.textContent).toContain('embeddinggemma-2')

    // It outlives the status line's next change, and goes when the person moves on to another note.
    ingest({ working: { phase: 'indexing', done: 0, total: null, memberIndex: null, memberCount: null } })
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(document.querySelector('[data-testid="model-ready"]')).not.toBeNull()

    ingest({ embedded: { ...embedReport } })
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(document.querySelector('[data-testid="model-ready"]'), 'the next pass supersedes the announcement').toBeNull()
  })

  const readyReport = { ...embedReport, chunks_seen: 1, current: 1, embedded: 1, fetched: { id: 'embeddinggemma-2', bytesTotal: 309_855_456 } }

  it('asks once and then uses the answer', async () => {
    scenario.current = 'vault'
    focused.current = false
    notified.permission = 'not-determined'
    notified.answer = 'granted'
    await start()

    ingest({ embedded: { ...readyReport } })
    await vi.waitFor(() => expect(notified.sent.length).toBe(1), { timeout: 2000 })
    // The prompt is not re-asked for the next model: the answer is on record.
    ingest({ embedded: { ...readyReport } })
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(notified.asked).toBe(1)
    expect(notified.sent.length).toBe(2)
  })

  it('keeps the taskbar out of it while the window is focused', async () => {
    scenario.current = 'vault'
    focused.current = true
    await start()
    ingest({ embedded: { ...readyReport } })
    await vi.waitFor(() => expect(document.querySelector('[data-testid="model-ready"]')).not.toBeNull(), { timeout: 2000 })
    await new Promise((resolve) => setTimeout(resolve, 80))
    // The banner is the announcement when they are looking at it; a second copy is noise.
    expect(notified.sent).toEqual([])
  })

  it('says so in the taskbar when nobody is looking', async () => {
    scenario.current = 'vault'
    focused.current = false
    await start()
    ingest({ embedded: { ...readyReport } })
    await vi.waitFor(() => expect(notified.sent.length).toBe(1), { timeout: 2000 })
    expect(notified.sent[0].body).toContain('embeddinggemma-2')
    // No permission question when the OS already answered one.
    expect(notified.asked).toBe(0)
  })

  it('asks once about notifications, and takes a no for an answer', async () => {
    scenario.current = 'vault'
    focused.current = false
    notified.permission = 'not-determined'
    notified.answer = 'denied'
    await start()

    ingest({ embedded: { ...readyReport } })
    await vi.waitFor(() => expect(notified.asked).toBe(1), { timeout: 2000 })
    expect(notified.sent, 'a question is not permission').toEqual([])

    // The next finished model must not ask the same question again.
    ingest({ embedded: { ...readyReport } })
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(notified.asked, 'a refusal is not a question to repeat').toBe(1)
    expect(notified.sent).toEqual([])
  })

  it('forgets the announcement when the folder changes', async () => {
    // "model ready · meanings on now" is a fact about the folder whose notes were embedded. Carried into the next
    // folder it becomes a claim about a folder where nothing was fetched.
    scenario.current = 'vault'
    extraRecent.current = 'D:\\other'
    await start()

    ingest({ embedded: { ...readyReport } })
    await vi.waitFor(() => expect(document.querySelector('[data-testid="model-ready"]')).not.toBeNull(), { timeout: 2000 })

    openRecentFolder('D:\\other')
    await vi.waitFor(() => expect(document.querySelector('[data-testid="model-ready"]')).toBeNull(), { timeout: 2000 })
    extraRecent.current = null
  })

  it('draws a download bar out of np’s bytes', async () => {
    // The bar exists to answer "is anything happening?" during a several-minute download. It is drawn from np's own
    // counters — and when np does not announce a total, the window shows movement without pretending to know how far.
    scenario.current = 'vault'
    await start()

    ingest({ working: { phase: 'fetching', done: 155 * 1024 * 1024, total: 310 * 1024 * 1024, memberIndex: 1, memberCount: 2 } })
    const bar = await vi.waitFor(() => {
      const found = document.querySelector('footer.status progress')
      expect(found, 'a fetch with a known size gets a determinate bar').not.toBeNull()
      return found as HTMLProgressElement
    }, { timeout: 2000 })
    expect(Number(bar.getAttribute('max'))).toBe(310 * 1024 * 1024)
    expect(Number(bar.value)).toBe(155 * 1024 * 1024)
    await vi.waitFor(() => expect(document.querySelector('footer.status .text')!.textContent).toContain('model part 1 of 2'))

    ingest({ working: { phase: 'fetching', done: 1024, total: null, memberIndex: null, memberCount: null } })
    await vi.waitFor(() => {
      // Unknown size is movement without a number, never a bar parked at zero.
      expect(document.querySelector('footer.status progress')).toBeNull()
      expect(document.querySelector('footer.status [role="progressbar"]')).not.toBeNull()
    }, { timeout: 2000 })

    // And no counters at all means no bar: `indexing` arrives with nothing measurable (§18.12).
    ingest({ working: { phase: 'indexing', done: 0, total: null, memberIndex: null, memberCount: null } })
    await vi.waitFor(() => {
      expect(document.querySelector('footer.status progress')).toBeNull()
      expect(document.querySelector('footer.status [role="progressbar"]')).toBeNull()
    }, { timeout: 2000 })
  })
  it('reveals the log file itself, not a box of text', async () => {
    // The report: "Open log folder" opened a small window full of copied diagnostics text. It was `openPath` being
    // refused by the capability set, and the failure fallback showing what had been copied for "Copy details".
    scenario.current = 'vault'
    await start()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'd', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('What Jott is doing'))

    const button = document.querySelector('[data-testid="show-log"]') as HTMLButtonElement
    expect(button, 'the drawer offers one way to the log').not.toBeNull()
    expect(button.textContent).toContain('Show log file')
    expect(button.disabled).toBe(false)
    button.dispatchEvent(new MouseEvent('click', { bubbles: true }))

    // The file, named in full, so Explorer opens with it selected rather than loose in a folder of stamps.
    await vi.waitFor(() =>
      expect(revealed.current).toEqual(['C:\\Users\\chris\\AppData\\Roaming\\jott\\logs\\jott.jsonl']),
    )
  })

  it('will not offer to reveal a log that was never opened', async () => {
    scenario.current = 'vault'
    noLog.current = true
    await start()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'd', ctrlKey: true, shiftKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('What Jott is doing'))

    const button = document.querySelector('[data-testid="show-log"]') as HTMLButtonElement
    expect(button.disabled, 'nothing to reveal means a disabled button, not a reveal of nothing').toBe(true)
    button.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(revealed.current).toEqual([])
  })


  it('remembers word beginnings across a relaunch, and says so on the wire', async () => {
    // note-processor#6 arrived in np 0.5.x: `grand` reaches *grandmother* only when the request asks for it. The
    // toggle is off by default — widening changes what a query means — so the first thing worth proving is that an
    // untouched window sends `prefix: false` rather than hoping np's default matches ours.
    localStorage.removeItem(PREFIX_KEY)
    const first = await start()

    const box = searchBox()
    box.value = 'grand'
    box.dispatchEvent(new Event('input', { bubbles: true }))
    await vi.waitFor(() => expect(searchCalls.length).toBeGreaterThan(0))
    expect(searchCalls.at(-1)?.prefix, 'an untouched window searches whole words').toBe(false)

    // Asked for by name: a control beside the search box is one more thing competing with the question being typed,
    // and the tester asked for it in settings instead.
    expect(document.querySelectorAll('.tools input[type="checkbox"]').length, 'the toolbar no longer carries it').toBe(0)

    const toggle = await prefixToggleInSettings()
    expect(toggle.checked).toBe(false)

    toggle.checked = true
    toggle.dispatchEvent(new Event('change', { bubbles: true }))
    await vi.waitFor(() => expect(localStorage.getItem(PREFIX_KEY)).toBe('1'))
    // Flipping it re-runs the query that is already typed, immediately: a debounce here would read as a click that
    // changed nothing about the results on screen.
    await vi.waitFor(() => expect(searchCalls.at(-1)?.prefix).toBe(true))

    unmount(first.app)
    const second = await start()

    const again = await prefixToggleInSettings()
    expect(again.checked, 'the choice is the app’s memory, not this window’s').toBe(true)
    const box2 = searchBox()
    box2.value = 'grand'
    box2.dispatchEvent(new Event('input', { bubbles: true }))
    await vi.waitFor(() => expect(searchCalls.at(-1)?.prefix).toBe(true))

    expect(second.errors).toEqual([])
  })


  it('says which words note-processor widened, and marks the rows it reached that way', async () => {
    // note-processor#6: a widened answer must not look like an exact one. np names the words it widened and flags
    // the row; the window prints both, because "3 results" for a search that silently grew is the same family of
    // lie as a `mode` word that claimed vectors ran when they did not.
    widening.on = true
    const { errors } = await start()

    const box = searchBox()
    box.value = 'grand'
    box.dispatchEvent(new Event('input', { bubbles: true }))

    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('also matched word beginnings (grand)'))
    expect(document.body.textContent ?? '').toContain('from the start of a word')
    // The mark covers the letters that matched — `grand` — and not the whole word np widened it into.
    const marks = [...document.querySelectorAll('.results mark')].map((node) => node.textContent)
    expect(marks).toEqual(['grand'])

    widening.on = false
    expect(errors).toEqual([])
  })


  it('downloads the embedding model from its button, and switches embeddings on when it lands', async () => {
    // Pressing Download is the consent: once the bytes are here np is asked to switch embeddings on, and the pass runs
    // at once, because a click whose result waits for the next save looks exactly like a click that did nothing.
    incompleteSettings.current = true
    scenario.current = 'vault'
    await start()

    commands.length = 0
    await downloadEmbeddingModel()
    expect(embeddingStub.downloads).toBe(1)

    await vi.waitFor(() => expect(commands).toContain('set_consent'), { timeout: 2000 })
    await vi.waitFor(() => expect(commands, 'a yes means go, not "yes, whenever a save happens next"').toContain('ingest_all'), {
      timeout: 2000,
    })
    incompleteSettings.current = false
  })

  it('shows the download strip as soon as note-processor says bytes are arriving', async () => {
    // The strip reads np's fetch markers, which costs a poll. A `fetching` progress line is the moment to spend it:
    // without that trigger the bar waits for some other reason to re-ask, and "no bar" is exactly what somebody
    // watching a first download notices.
    scenario.current = 'vault'
    await start()

    modelStatus.current.downloading = { modelId: 'embeddinggemma-2', bytesDone: 12_000_000, bytesTotal: 309_855_456 }
    ingest({ working: { phase: 'fetching', done: 12_000_000, total: 309_855_456, memberIndex: null, memberCount: null } })

    const banner = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="download-banner"]')
      expect(el, 'a fetching line from np should put the strip on screen').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(banner.textContent).toContain('downloading embeddinggemma-2')
    modelStatus.current.downloading = null
  })

  it('leaves nothing on screen after a yes that went through', async () => {
    // Removed at the tester's request: *"can we remove this message… we don't need it anymore, because now the user
    // accepts it by downloading the model."* They were right. The card answered "what happened when I clicked?" ten
    // seconds after a click whose result is now a strip crossing the window with a byte count on it — and it came
    // with three buttons for copying, retrying and complaining about something that was visibly working.
    incompleteSettings.current = true
    scenario.current = 'needs-embedding'
    confirmed.current = true
    const { errors } = await start()

    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('indexed but not embedded'))
    const button = [...document.querySelectorAll('button')].find((b) => b.textContent === 'Set up embeddings')
    button!.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await downloadEmbeddingModel()

    // The press really happened — core answered it — and then the window goes quiet about it.
    await vi.waitFor(() => expect(commands).toContain('set_consent'), { timeout: 2000 })
    await new Promise((resolve) => setTimeout(resolve, 150))
    closeSettings()

    expect(document.querySelector('[data-testid="consent-card"]')).toBeNull()
    const labels = [...document.querySelectorAll('button')].map((b) => b.textContent?.trim())
    for (const gone of ['Copy what happened', 'Try again', 'Read the note-processor request']) {
      expect(labels, `the ${gone} button went with the card`).not.toContain(gone)
    }

    // And not on screen in another form either: no receipt sentence anywhere in the window.
    const text = document.body.textContent ?? ''
    expect(text).not.toContain('note-processor wrote embeddings.provider')
    expect(text).not.toContain('Jott wrote models.auto_fetch = true')

    // Where it *is* still readable: the settings panel, which somebody opens precisely to ask what the state is.
    ;(document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="settings-nav-models"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('[data-testid="settings-nav-models"]') as HTMLButtonElement).click()
    const panel = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="settings-embeddings"]')
      expect(el, 'the panel answers the question the card no longer needs to').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(panel.textContent).toContain('note-processor wrote embeddings.provider')

    incompleteSettings.current = false
    expect(errors).toEqual([])
  })

  it('says what np refused and that Jott changed nothing of its own', async () => {
    // A refusal has to be legible as a refusal. The important half is the guardrail: after a refused Yes,
    // `models.auto_fetch` must read as untouched rather than as allowed.
    incompleteSettings.current = true
    scenario.current = 'needs-embedding'
    confirmed.current = true
    consentAnswer.current = 'refused'
    const { errors } = await start()

    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('indexed but not embedded'))
    const button = [...document.querySelectorAll('button')].find((b) => b.textContent === 'Set up embeddings')
    button!.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await downloadEmbeddingModel()

    await vi.waitFor(() => expect(commands).toContain('set_consent'), { timeout: 2000 })
    closeSettings()
    const card = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="consent-card"]')
      expect(el, 'a refusal is the one thing the card must never soften').not.toBeNull()
      expect(el!.textContent).toContain('no pinned model "no-such"')
      return el as HTMLElement
    }, { timeout: 2000 })

    expect(card.textContent).toContain('no pinned model "no-such"')
    expect(card.textContent).toContain('left models.auto_fetch alone')
    expect(card.textContent).not.toContain('provider = "local-model"')

    incompleteSettings.current = false
    expect(errors).toEqual([])
  })

  it('offers word beginnings on an empty answer, once, without deciding for anybody', async () => {
    // np says the folder is indexed and the whole-word search came back empty: the one moment where offering the
    // widening can change the answer. Pressing it widens *this* query and leaves the remembered preference alone.
    localStorage.removeItem(PREFIX_KEY)
    searchSays.indexed = true
    const { errors } = await start()

    const box = searchBox()
    box.value = 'zzz'
    box.dispatchEvent(new Event('input', { bubbles: true }))

    const offer = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="widen-offer"]') as HTMLButtonElement | null
      expect(el, 'an indexed folder with no whole-word hits should offer the widening').not.toBeNull()
      return el!
    }, { timeout: 2000 })

    searchCalls.length = 0
    offer.click()
    await vi.waitFor(() => expect(searchCalls.at(-1)?.prefix).toBe(true))
    // The remembered choice is untouched — that is what the checkbox beside the box is for.
    expect(localStorage.getItem(PREFIX_KEY)).toBeNull()
    const toggle = await prefixToggleInSettings()
    expect(toggle.checked, 'a one-off offer must not move the toggle').toBe(false)
    ;(document.querySelector('[data-testid="close-settings"]') as HTMLButtonElement).click()

    // Typing a new question starts from the remembered setting again.
    const again = searchBox()
    again.value = 'zzzu'
    again.dispatchEvent(new Event('input', { bubbles: true }))
    await vi.waitFor(() => expect(searchCalls.at(-1)?.prefix).toBe(false))

    searchSays.indexed = null
    expect(errors).toEqual([])
  })


  it('marks the note with the rules that produced its row', async () => {
    // The one-off widening (pressing *try matching word beginnings*) asks np with `prefix: true`. If the window then
    // paints the results and opens the note with whole-word rules, the letters underlined are not the ones that
    // matched — and in this fixture it is visibly wrong: whole-word marking lights up inside *agrand* as well.
    localStorage.removeItem(PREFIX_KEY)
    searchSays.indexed = true
    const { errors } = await start()

    const box = searchBox()
    box.value = 'grand'
    box.dispatchEvent(new Event('input', { bubbles: true }))
    const offer = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="widen-offer"]') as HTMLButtonElement | null
      expect(el, 'the empty indexed folder should offer the widening').not.toBeNull()
      return el!
    }, { timeout: 2000 })

    // np answers the widened request with the family note.
    widening.on = true
    offer.click()
    const row = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.results button')].find((b) => b.querySelector('.hit-path')?.getAttribute('data-path') === 'family.md')
      expect(el, 'the widened search should put a row on screen').not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })

    // The row marks one stretch — `grand` at the start of *grandmother* — not two.
    expect([...row.querySelectorAll('mark')].map((m) => m.textContent)).toEqual(['grand'])

    row.click()
    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('grandmother'), { timeout: 2000 })
    // The note's own marks are the same `matchRanges` call with the same flag (`highlightPrefix`), and jsdom never
    // paints CodeMirror's document — `.cm-content` is empty here — so there is nothing on screen to count. That half
    // is pinned in `highlight.test.ts` (prefix rules mark only *grandmother*) and by the request below, which is what
    // decides the flag in the first place.
    expect(
      (searchCalls.at(-1) as { prefix?: boolean } | undefined)?.prefix,
      'the note was opened from a widened request',
    ).toBe(true)

    widening.on = false
    searchSays.indexed = null
    expect(errors).toEqual([])
  })


  it('keeps what np answered when a later refusal arrives', async () => {
    // After a press, np can still refuse the pass it was asked to run. The receipt is quiet now (`outcomeNeedsCard`),
    // but a refusal is never quiet: what must not happen is the card reverting to paste-advice about a file np has
    // already written, or losing np's sentence on the floor.
    scenario.current = 'needs-embedding'
    confirmed.current = true
    const { errors } = await start()

    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('indexed but not embedded'))
    const button = [...document.querySelectorAll('button')].find((b) => b.textContent === 'Set up embeddings')
    expect(button, 'the offer line has no way to take it up').not.toBeNull()
    button!.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await downloadEmbeddingModel()

    // The yes went through, so nothing is said about it yet.
    await vi.waitFor(() => expect(commands).toContain('set_consent'), { timeout: 2000 })
    await new Promise((resolve) => setTimeout(resolve, 150))
    closeSettings()
    expect(document.querySelector('[data-testid="consent-card"]')).toBeNull()

    // np refuses the next pass, for its own reason.
    ingest({ refused: { message: 'configuration error: config io: embeddings.model names no installed model' } })

    const both = await vi.waitFor(() => {
      const text = document.body.textContent ?? ''
      expect(text).toContain('embeddings.model names no installed model')
      return text
    }, { timeout: 2000 })

    // np's own sentence, on a card, and never the paste-advice again: those lines are in the file already, and
    // telling somebody to add them is a contradiction the window used to print.
    expect(both).toContain('embeddings.model names no installed model')
    expect(both).not.toContain('Copy these settings')
    expect(errors).toEqual([])
  })


  it('tells the editor which colour scheme the desktop is in', async () => {
    // The complaint: "the cursor is near invisible in dark mode". Part of the answer is ours to fix and part is
    // CodeMirror's — it painted its light-facet caret because nothing ever told it otherwise. `cm-dark` on the
    // editor element is the observable half of that being fixed.
    scenario.current = 'vault'
    media.reset(true)
    const { errors } = await start()

    const row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
    expect(row, 'the fixture has a note to open').not.toBeNull()
    row.dispatchEvent(new MouseEvent('click', { bubbles: true }))

    await vi.waitFor(() => expect(document.querySelector('.cm-editor')).not.toBeNull(), { timeout: 2000 })
    expect(document.querySelector('.cm-editor.jott-dark'), 'a dark desktop means a dark CodeMirror').not.toBeNull()

    // The desktop changes its mind while the note is open. The editor follows — same element, so the buffer and any
    // unsaved typing inside it survive the switch.
    const before = document.querySelector('.cm-editor')
    media.set(false)
    await vi.waitFor(() => expect(document.querySelector('.cm-editor.jott-dark')).toBeNull(), { timeout: 2000 })
    expect(document.querySelector('.cm-editor'), 'rebuilding the editor would drop what was typed').toBe(before)

    expect(errors).toEqual([])
  })


  it('keeps the daily note quiet at launch until Today is asked for', async () => {
    // Opening a folder runs no daily pass automatically; pressing Ctrl+Shift+T or clicking Today opens it on demand.
    scenario.current = 'vault'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="empty-state"]')).not.toBeNull(), { timeout: 2000 })
    expect(document.querySelector('[data-testid="today"]'), 'not shown before asked').toBeNull()
    expect(commands, 'nothing asks core for the daily loop on cold open').not.toContain('open_today')
    expect(commands).not.toContain('list_items')

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'T', ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="today"]')).not.toBeNull(), { timeout: 2000 })
    expect(commands).toContain('open_today')
    expect(commands).toContain('list_items')
    expect(errors).toEqual([])
  })

  it('closes the note on Ctrl+W or Close, while Escape leaves the note open', async () => {
    scenario.current = 'vault'
    const { errors } = await start()

    expect(document.querySelector('[data-testid="note-menu"]'), 'with nothing open there is nothing to close').toBeNull()

    ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })
    noteMenu()
    ;(document.querySelector('[data-testid="editor-close"]') as HTMLButtonElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))

    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).toBeNull(), { timeout: 2000 })
    expect(document.querySelector('[data-testid="empty-state"]'), 'with a folder open, the empty pane lists recent notes').not.toBeNull()
    expect(document.querySelector('[data-testid="note-menu"]'), 'and the menu goes with the note').toBeNull()
    expect(commands).not.toContain('save_note')

    // Bare Escape never throws away the open note; Ctrl+W closes it explicitly.
    ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(document.querySelector('.cm > .cm-editor'), 'Escape leaves the note open').not.toBeNull()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'w', ctrlKey: true, bubbles: true, cancelable: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).toBeNull(), { timeout: 2000 })

    // The note the window just had open is first in the recent list.
    expect(document.querySelector('[data-testid="recent-notes"]')?.textContent).toContain('inbox')
    expect(errors).toEqual([])
  })

  it('leaves the note alone when Escape arrives from inside a text field', async () => {
    // Escape in the search box is not a request to throw the visible note away — that key belongs to whoever is
    // typing, same rule as F2 and Delete.
    scenario.current = 'vault'
    const { errors } = await start()

    ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })

    const box = searchBox()
    box.focus()
    box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(document.querySelector('.cm > .cm-editor'), 'the note is still open').not.toBeNull()

    expect(errors).toEqual([])
  })


  /** Click a row in the tree and wait for CodeMirror to have the file. */
  async function openFromTree(name: string): Promise<void> {
    const row = [...document.querySelectorAll('.tree button')].find((b) => b.getAttribute('data-rel') === name || b.textContent?.includes(name))
    expect(row, `${name} is a row in the tree`).not.toBeUndefined()
    ;(row as HTMLButtonElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm-editor')).not.toBeNull(), { timeout: 2000 })
  }

  it('offers the format bubble over selected text in an editable note', async () => {
    scenario.current = 'vault'
    const { errors } = await start()
    await openFromTree('inbox.md')

    expect(document.querySelector('[data-testid="format-bar"]'), 'nothing selected, nothing over the text').toBeNull()
    selectText(11, 18)
    const bar = document.querySelector('[data-testid="format-bar"]') as HTMLElement
    expect(bar, 'a selection in a note you can edit brings the bubble up').not.toBeNull()
    const kinds = [...bar.querySelectorAll('button[data-mark]')].map((b) => b.getAttribute('data-mark'))
    expect(kinds).toEqual(['bold', 'italic', 'code', 'link', 'bullet', 'task', 'heading'])
    for (const b of bar.querySelectorAll('button[data-mark]')) {
      const mark = b.getAttribute('data-mark')
      expect(b.getAttribute('aria-pressed'), `${mark} says whether it applies`).toMatch(/^(true|false)$/)
    }
    // One row says which note this is.
    expect(document.querySelectorAll('.note-name'), 'the name is said once, not twice').toHaveLength(1)
    expect(document.querySelector('[data-testid="note-name"]')?.textContent).toContain('inbox')

    // Collapsing the selection takes it away again.
    selectText(11, 11)
    expect(document.querySelector('[data-testid="format-bar"]')).toBeNull()
    expect(errors).toEqual([])
  })

  it('presses bold into the buffer, and takes it off again', async () => {
    // jsdom runs CodeMirror for real here, so a click is allowed to prove the wiring end to end.
    scenario.current = 'vault'
    const { errors } = await start()
    await openFromTree('inbox.md')

    selectText(11, 18)
    const bold = () => document.querySelector('button[data-mark="bold"]') as HTMLButtonElement
    bold().dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toContain('**kumquat**'))
    await vi.waitFor(() => expect(bold().getAttribute('aria-pressed'), 'the selection is inside the pair it just wrapped').toBe('true'))

    bold().dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm-content')?.textContent).not.toContain('**'))
    await vi.waitFor(() => expect(bold().getAttribute('aria-pressed')).toBe('false'))

    // One press is one undo step.
    bold().dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toContain('**kumquat**'))
    document
      .querySelector('.cm-content')!
      .dispatchEvent(new KeyboardEvent('keydown', { key: 'z', ctrlKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm-content')?.textContent).not.toContain('**'))
    expect(errors).toEqual([])
  })

  it('undoes one press at a time', async () => {
    // Two presses inside half a second are one user event to CodeMirror's history unless each dispatch names one.
    scenario.current = 'vault'
    const { errors } = await start()
    await openFromTree('inbox.md')

    const content = document.querySelector('.cm-content') as HTMLElement
    const press = (mark: string) =>
      (document.querySelector(`button[data-mark="${mark}"]`) as HTMLButtonElement).dispatchEvent(
        new MouseEvent('click', { bubbles: true }),
      )

    selectText(11, 18)
    press('bold')
    await vi.waitFor(() => expect(content.textContent).toContain('**kumquat**'))
    const afterBold = content.textContent
    press('italic')
    await vi.waitFor(() => expect(content.textContent).toMatch(/[_*]kumquat[_*]\*\*/))

    const undo = () =>
      content.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', ctrlKey: true, bubbles: true }))
    undo()
    await vi.waitFor(() => expect(content.textContent).toBe(afterBold))
    expect(content.textContent, 'one Ctrl+Z takes back the italic and leaves the bold').toContain('**kumquat**')
    expect(errors).toEqual([])
  })

  it('formats from the keyboard as well as the bar', async () => {
    scenario.current = 'vault'
    const { errors } = await start()
    await openFromTree('inbox.md')

    const content = document.querySelector('.cm-content') as HTMLElement
    content.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', ctrlKey: true, bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toContain('****'))
    expect(errors).toEqual([])
  })

  it('moves a list item with its sub-items on Tab, in one undo step (issue #34)', async () => {
    scenario.current = 'vault'
    const { errors } = await start()
    await openFromTree('inbox.md')

    const content = document.querySelector('.cm-content') as HTMLElement
    const view = EditorView.findFromDOM(content)!
    const doc = '- a\n- b\n  - b1\n1. one\n2. two'
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: doc }, selection: { anchor: 5 } })
    const tab = (shiftKey = false) =>
      content.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey, bubbles: true, cancelable: true }))

    tab()
    expect(view.state.doc.toString()).toBe('- a\n  - b\n    - b1\n1. one\n2. two')
    tab(true)
    expect(view.state.doc.toString(), 'Shift+Tab brings item and sub-item back').toBe(doc)

    view.dispatch({ selection: { anchor: view.state.doc.line(5).from } })
    tab()
    expect(view.state.doc.line(5).text, 'under a numbered item it nests at the content column, as a new list from 1').toBe('   1. two')

    content.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', ctrlKey: true, bubbles: true }))
    expect(view.state.doc.toString(), 'one Ctrl+Z takes back one move').toBe(doc)
    expect(errors).toEqual([])
  })

  it('completes [[ into a markdown link to another note (issue #34)', async () => {
    scenario.current = 'vault'
    extraNodes.list = [
      { rel: 'birds', kind: 'Folder', size: 0, mtimeMs: 1_700_000_000_000, state: null },
      { rel: 'birds/kestrel notes.md', kind: 'Note', size: 9, mtimeMs: 1_700_000_000_000, state: 'Indexed' },
    ]
    const { errors } = await start()
    await openFromTree('inbox.md')
    const view = EditorView.findFromDOM(document.querySelector('.cm-content') as HTMLElement)!
    const { startCompletion, currentCompletions, acceptCompletion } = await import('@codemirror/autocomplete')

    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: 'See [[kes' }, selection: { anchor: 9 } })
    startCompletion(view)
    await vi.waitFor(() => expect(currentCompletions(view.state).map((c) => c.label)).toEqual(['kestrel notes']), { timeout: 2000 })
    // CodeMirror ignores an accept within its interaction delay (75 ms) of the list opening.
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(acceptCompletion(view)).toBe(true)
    expect(view.state.doc.toString(), 'a standard link, bracketed because the name has a space').toBe(
      'See [kestrel notes](<birds/kestrel notes.md>)',
    )
    expect(errors).toEqual([])
  })

  it('ticks tasks on Ctrl+Enter, marks their boxes, and renumbers a list Tab nests (issue #34)', async () => {
    scenario.current = 'vault'
    const { errors } = await start()
    await openFromTree('inbox.md')
    const content = document.querySelector('.cm-content') as HTMLElement
    const view = EditorView.findFromDOM(content)!
    const key = (init: KeyboardEventInit) =>
      content.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }))

    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: '- [ ] one ^t-7f3a\n- [x] two\nprose' } })
    view.dispatch({ selection: { anchor: 3, head: 12 + 8 } })
    key({ key: 'Enter', ctrlKey: true })
    expect(view.state.doc.toString(), 'every task the selection touches flips; the ID stays').toBe('- [x] one ^t-7f3a\n- [ ] two\nprose')
    expect(content.querySelectorAll('.cm-jott-box').length, 'each box is marked as clickable').toBe(2)

    view.dispatch({ selection: { anchor: view.state.doc.length } })
    key({ key: 'Enter', ctrlKey: true })
    expect(view.state.doc.toString(), 'on prose Ctrl+Enter keeps its ordinary meaning').toBe('- [x] one ^t-7f3a\n- [ ] two\nprose\n')

    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: '1. a\n2. b\n3. c' }, selection: { anchor: 6 } })
    key({ key: 'Tab' })
    expect(view.state.doc.toString()).toBe('1. a\n   1. b\n2. c')
    expect(errors).toEqual([])
  })

  it('watches for a download after Index now, and keeps the bar through a status read that failed (issue #33)', async () => {
    scenario.current = 'vault'
    const { errors } = await start()
    const indexNow = await vi.waitFor(() => {
      const button = [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Index now')
      expect(button, 'the folder has notes waiting').not.toBeUndefined()
      return button as HTMLButtonElement
    }, { timeout: 2000 })
    indexNow.click()
    await vi.waitFor(() => expect(commands).toContain('ingest_all'), { timeout: 2000 })

    // The first readings found no marker; np writes it a moment later. The window has to still be looking.
    modelStatus.current = { ...modelStatus.current, downloading: { modelId: 'embeddinggemma-2', bytesDone: 1048576, bytesTotal: 309855456 } }
    await vi.waitFor(() => expect(document.querySelector('[data-testid="download-banner"]')).not.toBeNull(), { timeout: 4000 })

    // A read that fails is "could not ask", not "the download ended".
    statusFails.on = true
    const asked = commands.filter((c) => c === 'embeddings_status').length
    await vi.waitFor(() => expect(commands.filter((c) => c === 'embeddings_status').length).toBeGreaterThan(asked + 1), { timeout: 5000 })
    expect(document.querySelector('[data-testid="download-banner"]'), 'the bar survives a failed read').not.toBeNull()
    expect(errors).toEqual([])
  }, 15000)

  it('shows the ranking model downloading on the main screen, not only in Settings (issue #34)', async () => {
    scenario.current = 'vault'
    rerankerOver.current = { present: false, busy: 'fetching', downloading: { modelId: 'bge-reranker-v2-m3', bytesDone: 104857600, bytesTotal: 635674432 } }
    const { errors } = await start()
    await vi.waitFor(
      () => expect(document.querySelector('[data-testid="rerank-download"]')?.textContent).toContain('downloading the ranking model · 100 MB of 606 MB'),
      { timeout: 2000 },
    )
    rerankerOver.current = {}
    await vi.waitFor(() => expect(document.querySelector('[data-testid="rerank-download"]')).toBeNull(), { timeout: 4000 })
    expect(errors).toEqual([])
  }, 10000)

  it('keeps a list going when you press Enter', () => {
    // A claim about what `Editor.svelte` installs, not about a rendered newline: jsdom gives CodeMirror no layout to
    // measure, so the keystroke itself cannot be driven here.
    //
    // This behaviour is not new in 0.0.27 and the release notes must not say it is: `markdown()` installs the language
    // pack's keymap itself (`addKeymap` defaults to true) at `Prec.high`, so Enter has continued a list since 0.0.26.
    // A second copy of that keymap, installed at ordinary precedence underneath it, could never run — which is why
    // this pins the call rather than a spread that looked like the reason.
    const source = readFileSync(join(process.cwd(), 'src', 'lib', 'Editor.svelte'), 'utf8')
    // Read the code, not the prose beside it: this file now explains in a comment why the keymap is absent, and a pin
    // that trips over the word would test nothing but spelling.
    const code = source.replace(/^\s*\/\/.*$/gm, '')
    expect(code).toMatch(/\bmarkdown\(/)
    expect(code, 'a second copy of the keymap sits below the one markdown() installs and can never run').not.toMatch(
      /markdownKeymap/,
    )
  })

  it('says the note’s folder quietly and keeps the bubble out of the text', () => {
    // Claims about what the stylesheets say — jsdom computes no layout. The folder in the top bar is muted beside the
    // note's own name, and the bubble floats over the page instead of taking a row the text would have to move for.
    const top = readFileSync(join(process.cwd(), 'src', 'lib', 'TopBar.svelte'), 'utf8')
    expect(rule(top, '.note-name')).toContain('var(--faint)')
    expect(rule(top, '.note-name b')).toContain('var(--ink)')

    const editor = readFileSync(join(process.cwd(), 'src', 'lib', 'Editor.svelte'), 'utf8')
    expect(rule(editor, '.format-bar'), 'the bubble floats over the text').toContain('position: absolute')
  })

  it('paints markdown with its own classes, not CodeMirror’s defaults', async () => {
    // A DOM assertion, deliberately, where its neighbours are stylesheet pins. `markdownStyle` was installed as a
    // *fallback* highlight style behind another fallback, so CodeMirror's default won every tag we also claim: the
    // buffer carried `.ͼ7` and friends and not one of our `md-` classes, and had done since 0.0.9 — headings were
    // never sized by us, bold was never ours, and the faded markers were the default style's grey. Every pin over
    // these classes stayed green the whole time, because a class named in a stylesheet is easy to prove and
    // impossible to see. This asks the rendered editor what it actually put on the page.
    scenario.current = 'vault'
    const { errors } = await start()
    await openFromTree('inbox.md')

    expect(document.querySelector('.cm-content .md-h1'), 'the heading line carries our own class').not.toBeNull()
    expect(document.querySelector('.cm-content .md-meta'), 'the `#` itself carries our own class').not.toBeNull()

    // Bold needs marked text, and the bubble is how a person makes some: select the word, press Bold, and the class
    // must arrive on the word rather than staying CodeMirror's.
    selectText(11, 18)
    ;(document.querySelector('button[data-mark="bold"]') as HTMLButtonElement).dispatchEvent(
      new MouseEvent('click', { bubbles: true }),
    )
    await vi.waitFor(() => expect(document.querySelector('.cm-content .md-strong'), 'bold text carries our own class').not.toBeNull())
    expect(errors).toEqual([])
  })

  it('does not underline headings, because links already own that cue', () => {
    // A claim about what the stylesheet says — jsdom paints no text. `defaultHighlightStyle`, which this window
    // installs itself, styles `tags.heading` with `textDecoration: "underline"` and nothing of ours cancelled it, so
    // every title in a note wore the one cue that means "there is somewhere to click". Underline belongs to links.
    const editor = readFileSync(join(process.cwd(), 'src', 'lib', 'Editor.svelte'), 'utf8')
    for (const level of ['h1', 'h2', 'h3', 'h4', 'h5', 'h6']) {
      // Matched through `.cm-content`, not on the class alone: CodeMirror's own generated rule for
      // `tags.heading` is deeper in the cascade than a bare `.md-h1`, and a pin that accepted the weaker selector
      // passed while the screen still showed an underline under every title.
      expect(rule(editor, `.cm :global(.cm-content .md-${level})`), `heading ${level}`).toContain(
        'text-decoration: none',
      )
    }
  })

  it('sits the format bubble over the selection it formats', () => {
    // Another claim about the stylesheet: the bubble is placed from the selection's own coordinates, so it is
    // positioned absolutely inside the editor pane, which is the box those coordinates are measured from.
    const editor = readFileSync(join(process.cwd(), 'src', 'lib', 'Editor.svelte'), 'utf8')
    expect(rule(editor, '.editor')).toContain('position: relative')
    expect(rule(editor, '.format-bar')).toContain('position: absolute')
    expect(editor).toContain('coordsAtPos(range.from)')
  })

  it('makes an engaged button look engaged rather than focused', () => {
    // Third claim about the stylesheet. `app.css` gives every `:focus-visible` element a 2 px ink outline, and the
    // pressed state was a faint fill plus a border of similar weight — at this size the two read as the same thing,
    // which is how a bar whose entire promise is "lit means it applies here" ends up looking like the mouse is on a
    // button. Pressed gets an inner edge; focus keeps the outer ring. They must not be the same drawing.
    const editor = readFileSync(join(process.cwd(), 'src', 'lib', 'Editor.svelte'), 'utf8')
    expect(rule(editor, ".format-bar button[aria-pressed='true']")).toContain('inset')
    expect(rule(editor, '.format-bar button:focus-visible')).toContain('outline')
  })

  it('gives note-processor’s own index no format bar and no shortcuts', async () => {
    scenario.current = 'vault'
    readNoteSays.catalogue = true
    const { errors } = await start()
    await openFromTree('INDEX.md')

    selectText(0, 4)
    expect(document.querySelector('[data-testid="format-bar"]'), 'np wrote this file').toBeNull()
    // The name row stays — looking is allowed, and the window says which of the two it is showing. What goes is the
    // offer to format a file core refuses to write.
    const name = document.querySelector('[data-testid="note-name"]')
    expect(name?.textContent).toContain('INDEX.md')
    expect(document.body.textContent).toContain('read-only')

    // Dispatched where CodeMirror actually listens. Its keydown handler is on `.cm-content`, and events bubble
    // upwards, never down — a keystroke aimed at `document.body` never reaches the editor, with or without the
    // read-only guard, so the assertion below would pass even if that guard were deleted. Verified by deleting it.
    const before = document.querySelector('.cm-content')?.textContent ?? ''
    document
      .querySelector('.cm-content')!
      .dispatchEvent(new KeyboardEvent('keydown', { key: 'b', ctrlKey: true, bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(document.querySelector('.cm-content')?.textContent, 'a shortcut must not touch it either').toBe(before)

    readNoteSays.catalogue = false
    expect(errors).toEqual([])
  })

  it('opens note-processor’s own index without offering to edit it', async () => {
    // "I can not open the Index.md file. Can we make it visible but read only?" — so looking is allowed and
    // typing is not, and the window says which of the two it is showing.
    scenario.current = 'vault'
    readNoteSays.catalogue = true
    const { errors } = await start()

    const row = [...document.querySelectorAll('.tree button')].find((b) => b.getAttribute('data-rel') === 'INDEX.md')
    expect(row, 'np’s catalogue is a row in the tree').not.toBeUndefined()
    expect((row as HTMLButtonElement).disabled, 'a row you cannot click reads as a broken file').toBe(false)

    ;(row as HTMLButtonElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))

    await vi.waitFor(() => expect(document.querySelector('.cm-editor')).not.toBeNull(), { timeout: 2000 })
    const content = document.querySelector('.cm-content') as HTMLElement
    expect(content.getAttribute('contenteditable'), 'np wrote this file; Jott does not offer to change it').toBe('false')
    // The words, not the markers: Live preview (the default view) hides the `_` around them off the caret's line.
    expect(document.body.textContent ?? '').toContain('generated by note-processor')
    expect(document.body.textContent ?? '').toContain('note-processor’s own index')

    // Ctrl+S in a file nobody may write: no command, and the reason on screen.
    commands.length = 0
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(commands, 'saving np’s catalogue is not something Jott sends').not.toContain('save_note')
    expect(document.body.textContent ?? '').toContain('cannot be edited')

    // An ordinary note next to it is still editable — the flag is per file, not a mode for the window.
    const note = [...document.querySelectorAll('.tree button')].find((b) => b.getAttribute('data-rel') === 'inbox.md')
    ;(note as HTMLButtonElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm-content')?.getAttribute('contenteditable')).toBe('true'), { timeout: 2000 })

    readNoteSays.catalogue = false
    expect(errors).toEqual([])
  })


  it('moves a note into a folder that does not exist yet', async () => {
    // "I can right click on a note and select Move to…, but I see only an empty field — there is no folder inside
    // it. So add an add-folder button, and then the file moves there." The vault fixture has no folders at all, so
    // this is exactly the state that used to offer nothing.
    scenario.current = 'vault'
    const { errors } = await start()

    let row!: HTMLElement
    await vi.waitFor(() => {
      row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
      expect(row, 'the fixture has a note to move').not.toBeNull()
    }, { timeout: 2000 })
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 40, clientY: 90 }))

    // The menu is rendered by Svelte, so it arrives on the next microtask — asking for it synchronously is how a
    // test manages to fail at a thing that works.
    const moveItem = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.row-menu [role="menuitem"]')].find((b) => b.textContent === 'Move to…')
      expect(el, 'a note offers a move').not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    moveItem.click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="new-folder-name"]') as HTMLInputElement | null
      expect(el, 'the dialog offers a name for a folder that is not there yet').not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement

    // A blank name is not a destination: nothing is sent, and the reason is on screen.
    ;(document.querySelector('[data-testid="create-and-move"]') as HTMLButtonElement).click()
    await new Promise((resolve) => setTimeout(resolve, 120))
    expect(moveCalls.current, 'a refusal sends nothing').toEqual([])
    expect(document.body.textContent ?? '').toContain('Name the folder')

    // Re-query rather than reuse: the refusal message rendered beside the field, and a stale node would type into
    // nothing.
    const typed = document.querySelector('[data-testid="new-folder-name"]') as HTMLInputElement
    typed.value = 'ideas'
    typed.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('[data-testid="create-and-move"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toEqual(['create_folder', 'move_entry']), { timeout: 2000 })
    expect(moveCalls.current[0]).toMatchObject({ cmd: 'create_folder', rel: 'ideas' })
    expect(moveCalls.current[1]).toMatchObject({ cmd: 'move_entry', from: 'inbox.md', to: 'ideas/inbox.md' })
    await vi.waitFor(() => expect(document.querySelector('[data-testid="new-folder-name"]')).toBeNull(), { timeout: 2000 })

    expect(errors).toEqual([])
  })

  it('keeps the dialog open when the folder cannot be made', async () => {
    // A plan that half-succeeded is the worst outcome: the note is where it was, and the window said nothing. So a
    // failed create leaves the dialog up with the sentence, and sends no move after it.
    scenario.current = 'vault'
    moveSays.createFails = true
    const { errors } = await start()

    let row!: HTMLElement
    await vi.waitFor(() => {
      row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
      expect(row).not.toBeNull()
    }, { timeout: 2000 })
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 40, clientY: 90 }))
    const item = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.row-menu [role="menuitem"]')].find((b) => b.textContent === 'Move to…')
      expect(el).not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    item.click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="new-folder-name"]') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'ideas'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('[data-testid="create-and-move"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(document.body.textContent ?? '').toContain('permission denied'), { timeout: 2000 })
    expect(document.querySelector('[data-testid="new-folder-name"]'), 'the dialog stays so the name can be fixed').not.toBeNull()
    expect(moveCalls.current.map((c) => c.cmd), 'no move after a failed create').toEqual(['create_folder'])

    moveSays.createFails = false
    expect(errors).toEqual([])
  })

  describe('the settings panel', () => {
    /** Open the panel the way a person does from the header. */
    async function openPanel() {
      const button = await vi.waitFor(() => {
        const el = document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement | null
        expect(el, 'the window says where its settings are').not.toBeNull()
        return el!
      }, { timeout: 2000 })
      button.click()
      await vi.waitFor(() => expect(document.querySelector('[data-testid="settings"]')).not.toBeNull(), { timeout: 2000 })
    }

    const modeRadio = (mode: string) => document.querySelector(`[data-testid="mode-${mode}"]`) as HTMLInputElement | null
    const typed = (mode: string) => {
      const radio = modeRadio(mode)!
      radio.checked = true
      radio.dispatchEvent(new Event('change', { bubbles: true }))
    }

    it('offers all three ways to match, and the remembered choices are the ones ticked', async () => {
      scenario.current = 'vault'
      // Written before the window mounts: these are read once, at startup, which is the point of remembering them.
      localStorage.setItem(MODE_KEY, 'keyword')
      localStorage.setItem(PREFIX_KEY, '1')
      const { errors } = await start()

      await openPanel()
      for (const mode of ['keyword', 'hybrid', 'semantic']) {
        expect(modeRadio(mode), `it offers ${mode}`).not.toBeNull()
      }
      expect(modeRadio('keyword')!.checked, 'what was stored is what is ticked').toBe(true)
      expect(modeRadio('hybrid')!.checked).toBe(false)
      // The prefix choice lives in the panel too, and shows its remembered value rather than a default.
      expect((document.querySelector('[data-testid="settings-prefix"]') as HTMLInputElement).checked).toBe(true)
      expect(errors).toEqual([])
    })

    it('remembers the mode it was told and asks note-processor that way', async () => {
      scenario.current = 'vault'
      const first = await start()
      const errors = first.errors

      const box = (await vi.waitFor(() => {
        const el = searchBox() as HTMLInputElement | null
        expect(el).not.toBeNull()
        return el!
      }, { timeout: 2000 })) as HTMLInputElement
      box.value = 'kumquat'
      box.dispatchEvent(new Event('input', { bubbles: true }))
      await vi.waitFor(() => expect(searchCalls.length).toBeGreaterThan(0), { timeout: 2000 })
      // A window with no stored choice asks for both engines: the backend's own default, not our opinion.
      expect(searchCalls.at(-1)!.mode).toBe('hybrid')

      await openPanel()
      typed('keyword')

      // Changing the engine re-runs the query that is already in the box.
      await vi.waitFor(() => expect(searchCalls.at(-1)!.mode).toBe('keyword'), { timeout: 2000 })
      expect(localStorage.getItem(MODE_KEY), 'and it is kept for the next window').toBe('keyword')

      // The panel and the checkbox beside the box write one key, so they cannot disagree after a restart.
      unmount(first.app)
      commands.length = 0
      searchCalls.length = 0
      scenario.current = 'vault'
      const second = await start()
      const box2 = (await vi.waitFor(() => {
        const el = searchBox() as HTMLInputElement | null
        expect(el).not.toBeNull()
        return el!
      }, { timeout: 2000 })) as HTMLInputElement
      box2.value = 'kumquat'
      box2.dispatchEvent(new Event('input', { bubbles: true }))
      await vi.waitFor(() => expect(searchCalls.length).toBeGreaterThan(0), { timeout: 2000 })
      expect(searchCalls.at(-1)!.mode, 'the second window starts where the first left off').toBe('keyword')
      expect(second.errors).toEqual([])
      expect(errors).toEqual([])
    })

    it('warns about meanings-only where note-processor says there are no vectors', async () => {
      scenario.current = 'vault'
      const { errors } = await start()

      // The fixture's search answers `vectors: false`, which is the fact behind the warning. Nothing here invents it.
      // "grand" is the query this fixture answers with an empty list, so the sentence under test is the one about
      // there being nothing to find.
      const box = (await vi.waitFor(() => {
        const el = searchBox() as HTMLInputElement | null
        expect(el).not.toBeNull()
        return el!
      }, { timeout: 2000 })) as HTMLInputElement
      box.value = 'grand'
      box.dispatchEvent(new Event('input', { bubbles: true }))
      await vi.waitFor(() => expect(searchCalls.length).toBeGreaterThan(0), { timeout: 2000 })

      await openPanel()
      const notice = document.querySelector('[data-testid="settings-notice"]')
      expect(notice, 'the panel says what a meanings-only search would find here').not.toBeNull()
      expect(notice!.textContent!.toLowerCase()).toContain('no vectors')

      // And an empty meanings-only answer does not claim nothing matched: note-processor#11 leaves it unable to say.
      typed('semantic')
      await vi.waitFor(() => expect(searchCalls.at(-1)!.mode).toBe('semantic'), { timeout: 2000 })
      ;(document.querySelector('[data-testid="close-settings"]') as HTMLButtonElement).click()
      searchBox()
      const none = await vi.waitFor(() => {
        const el = document.querySelector('.results .none') as HTMLElement | null
        expect(el, 'an empty answer says something').not.toBeNull()
        return el!
      }, { timeout: 2000 })
      expect(none.textContent!.toLowerCase(), 'the sentence blames the missing vectors, not the notes').toContain('no vectors')
      expect(errors).toEqual([])
    })

    it('answers the embeddings question and shows what note-processor wrote', async () => {
      scenario.current = 'vault'
      incompleteSettings.current = true
      const { errors } = await start()

      await openPanel()
      await downloadEmbeddingModel()

      await vi.waitFor(() => expect(commands).toContain('set_consent'), { timeout: 2000 })
      const panel = await vi.waitFor(() => {
        const el = document.querySelector('[data-testid="settings-embeddings"]') as HTMLElement | null
        // The panel quotes np's own record rather than a hope about what the click did.
        expect(el!.textContent).toContain('embeddings.provider')
        return el!
      }, { timeout: 2000 })
      // …and says which key Jott itself wrote, beside it.
      expect(panel.textContent).toContain('models.auto_fetch')
      expect(errors).toEqual([])
    })

    it('closes on Escape before it closes the note, and opens on Ctrl+comma', async () => {
      scenario.current = 'vault'
      const { errors } = await start()

      // Open a note first: Escape with the panel up must dismiss the panel, not throw the note away behind it.
      ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
      await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })

      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: ',', ctrlKey: true, bubbles: true }))
      await vi.waitFor(() => expect(document.querySelector('[data-testid="settings"]')).not.toBeNull(), { timeout: 2000 })

      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      await vi.waitFor(() => expect(document.querySelector('[data-testid="settings"]')).toBeNull(), { timeout: 2000 })
      expect(document.querySelector('.cm > .cm-editor'), 'the note is still open behind it').not.toBeNull()

      expect(document.querySelector('[data-testid="close-settings"]'), 'the panel is gone').toBeNull()
      // A second Escape press has no overlay left to dismiss and keeps the note safely open.
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      await new Promise((resolve) => setTimeout(resolve, 60))
      expect(document.querySelector('.cm > .cm-editor')).not.toBeNull()
      expect(errors).toEqual([])
    })
  })

  it('dismisses one overlay per Escape press, even the ones that used to listen for the key themselves', async () => {
    // The bug: About and the drawer each had their own `window` Escape listener while `escapeAction`, which did not
    // know they existed, answered "close the note". One press closed About *and* threw the note away behind it.
    scenario.current = 'vault'
    const { errors } = await start()

    ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })

    runCommand('about')
    await vi.waitFor(() => expect(document.querySelector('[data-testid="about"]'), 'About opened').not.toBeNull(), { timeout: 2000 })

    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="settings"]')).toBeNull(), { timeout: 2000 })

    // The palette is one overlay too: Escape closes it and leaves the note.
    searchBox()
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="palette"]')).toBeNull(), { timeout: 2000 })
    expect(document.querySelector('.cm > .cm-editor'), 'the note behind the palette is still open').not.toBeNull()

    // And the note's own menu.
    noteMenu()
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="editor-close"]')).toBeNull(), { timeout: 2000 })
    expect(document.querySelector('.cm > .cm-editor'), 'the note behind it is still open').not.toBeNull()

    // And a dialog: Escape cancels what was asked, rather than answering it by closing the note.
    const row = await vi.waitFor(() => {
      const el = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 30, clientY: 60 }))
    const item = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.row-menu [role="menuitem"]')].find((b) => b.textContent === 'Move to…')
      expect(el).not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    item.click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="new-folder-name"]')).not.toBeNull(), { timeout: 2000 })

    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="new-folder-name"]')).toBeNull(), { timeout: 2000 })
    expect(document.querySelector('.cm > .cm-editor'), 'cancelling a dialog is not closing a note').not.toBeNull()
    expect(moveCalls.current, 'and it sent nothing').toEqual([])

    // Now nothing covers the screen: another Escape press leaves the note safely open.
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(document.querySelector('.cm > .cm-editor'), 'bare Escape never throws away the open note').not.toBeNull()
    expect(errors).toEqual([])
  })


  it('mirrors what was typed when the note is closed inside the mirror window', async () => {
    // §18.13: half a second of typing is the most a crash may take — so a note closed 200 ms after the last
    // keystroke still has to leave its text with core. The editor's cleanup used to cancel the pending mirror, which
    // made the close button and Escape two new ways of losing unsaved work, while the release notes promised the
    // opposite ("an unsaved buffer keeps its marker if you come back").
    scenario.current = 'vault'
    const { errors } = await start()

    ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).dispatchEvent(new MouseEvent('click', { bubbles: true }))
    const view = await vi.waitFor(() => {
      const dom = document.querySelector('.cm > .cm-editor') as HTMLElement | null
      expect(dom).not.toBeNull()
      const editor = EditorView.findFromDOM(dom!)
      expect(editor, 'the harness can reach the buffer').not.toBeNull()
      return editor!
    }, { timeout: 2000 })

    view.dispatch({ changes: { from: 0, insert: 'a line typed and not yet saved\n' } })
    // Deliberately no waiting: the mirror tick is 500 ms away, and this test has to finish inside it to prove that
    // teardown flushed rather than a timer having had time to fire.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'w', ctrlKey: true, bubbles: true, cancelable: true }))

    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).toBeNull(), { timeout: 2000 })
    expect(commands, 'the buffer reached core before the editor was destroyed').toContain('mirror_buffer')
    // Closing still writes nothing to the note itself: the mirror is core's memory, not a save.
    expect(commands).not.toContain('save_note')
    expect(errors).toEqual([])
  })


  it('forgets the search answer and the open note when the folder changes', async () => {
    // Two claims carried across a folder switch: the settings panel warned "this folder has no vectors yet" from an
    // answer note-processor gave about the *previous* folder, and the editor kept showing a `rel` that means nothing
    // in the new one — with a dirty buffer behind it, one autosave away from being written into someone else's file.
    scenario.current = 'vault'
    extraRecent.current = 'D:\\other'
    const { errors } = await start()

    // The note first: a search replaces the tree with results, so this is also the order a person reaches the
    // situation in — something open, something searched, then yesterday's folder from the recents list.
    let noteRow!: HTMLElement
    await vi.waitFor(() => {
      const el = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement | null
      expect(el, 'the fixture has a note to open').not.toBeNull()
      noteRow = el!
    }, { timeout: 2000 })
    noteRow.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })

    const box = (await vi.waitFor(() => {
      const el = searchBox() as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    box.value = 'kumquat'
    box.dispatchEvent(new Event('input', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.results')).not.toBeNull(), { timeout: 2000 })

    ;(document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="settings-notice"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('[data-testid="close-settings"]') as HTMLButtonElement).click()

    openRecentFolder('D:\\other')

    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor'), 'the other folder does not have this note open').toBeNull(), { timeout: 2000 })
    const reopened = searchBox()
    expect(reopened.value, 'the query went with the folder').toBe('')
    expect(document.querySelector('.results'), 'and so did the answer').toBeNull()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))

    // And the panel has no fact left to speak from: it warns about vectors only where np said there were none, in
    // *this* folder. Before this fix it repeated the old folder's answer as a property of the new one.
    ;(document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="settings"]')).not.toBeNull(), { timeout: 2000 })
    expect(document.querySelector('[data-testid="settings-notice"]'), 'no answer, no warning').toBeNull()

    extraRecent.current = null
    expect(errors).toEqual([])
  })


  it('does not offer rename and delete for note-processor’s own catalogue', async () => {
    // The row menu refuses (`actionsFor` returns nothing for a generated file); the note menu and the palette have to
    // agree with it, or the window offers two opposite answers about whether a file is touchable.
    scenario.current = 'vault'
    const { errors } = await start()

    let catalogue!: HTMLElement
    await vi.waitFor(() => {
      const el = document.querySelector('.tree button[data-kind="Generated"]') as HTMLElement | null
      expect(el, 'the fixture has np’s catalogue').not.toBeNull()
      catalogue = el!
    }, { timeout: 2000 })
    const offered = (id: string) => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'P', ctrlKey: true, shiftKey: true, bubbles: true }))
      mounted?.flush()
      const there = document.querySelector(`[data-command="${id}"]`) !== null
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      mounted?.flush()
      return there
    }

    // Nothing selected: neither is offered.
    expect(offered('rename'), 'nothing is selected').toBe(false)
    expect(offered('delete')).toBe(false)

    catalogue.click()
    await vi.waitFor(() => expect(document.querySelector('.cm-editor')).not.toBeNull(), { timeout: 2000 })
    expect(offered('rename'), 'selecting np’s file must not offer rename').toBe(false)
    expect(offered('delete')).toBe(false)
    noteMenu()
    expect(document.querySelector('[data-testid="editor-rename"]'), 'nor does its menu').toBeNull()
    expect(document.querySelector('[data-testid="editor-close"]'), 'closing is still offered').not.toBeNull()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))

    // And a note of ours offers both, so this is not the commands going quiet.
    const note = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
    note.click()
    await vi.waitFor(() => expect(offered('rename')).toBe(true), { timeout: 2000 })
    expect(offered('delete')).toBe(true)
    expect(errors).toEqual([])
  })


  it('says which folder it made when the move after it failed', async () => {
    // "Create then move" is two commands, and the first can succeed while the second is refused. Leaving np's
    // sentence alone in the status line would hide the fact that the vault now has a folder nobody asked for on
    // their own — so the dialog says what it did before it says what went wrong.
    scenario.current = 'vault'
    moveSays.moveFails = true
    const { errors } = await start()

    let row!: HTMLElement
    await vi.waitFor(() => {
      const el = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement | null
      expect(el).not.toBeNull()
      row = el!
    }, { timeout: 2000 })
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 40, clientY: 90 }))
    const item = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.row-menu [role="menuitem"]')].find((b) => b.textContent === 'Move to…')
      expect(el).not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    item.click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="new-folder-name"]') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'ideas'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('[data-testid="create-and-move"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toEqual(['create_folder', 'move_entry']), { timeout: 2000 })
    await vi.waitFor(() => {
      const said = document.querySelector('.ask [role="alert"]')?.textContent ?? ''
      expect(said, 'the dialog owns up to the folder it created').toContain('Created ideas')
    }, { timeout: 2000 })
    expect(document.querySelector('[data-testid="new-folder-name"]'), 'and leaves the dialog up').not.toBeNull()

    moveSays.moveFails = false
    expect(errors).toEqual([])
  })


  it('says what is missing when a note is asked for with no folder open', async () => {
    // Reported from Windows: first run, no folder open, click "+ folder", type a name, press Enter — nothing at all.
    // The sentence existed and was drawn below the tree while the dialog closed itself above it; what is pinned here is
    // that the answer now arrives in the dialog that stays open, and that no command is sent at all.
    scenario.current = 'empty'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('button[title^="New note"]')).not.toBeNull(), { timeout: 2000 })

    ;(document.querySelector('button[title^="New note"]') as HTMLButtonElement).click()
    const blocked = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="create-blocked"]')
      expect(el, 'the dialog says why this cannot happen yet. FORM=' + (document.querySelector('.ask')?.outerHTML ?? 'NO FORM')).not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect((blocked.textContent ?? '').toLowerCase()).toContain('no folder is open')

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'hello.md'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()
    await new Promise((resolve) => setTimeout(resolve, 40))

    expect(moveCalls.current, 'a blocked intention sends no command').toEqual([])
    const kept = document.querySelector('#rel') as HTMLInputElement
    expect(kept, 'the dialog stays open with the name typed').not.toBeNull()
    expect(kept.value).toBe('hello.md')

    // The folder button shares `createBlocked` with the note button, so it gets its own turn rather than riding on an
    // assertion made about its sibling. Cancelled by label: the blocked paragraph carries a button of its own, and
    // `.ask button` is not the one meant.
    const cancel = [...document.querySelectorAll('.ask button')].find((b) => b.textContent === 'Cancel') as HTMLButtonElement
    cancel.click()
    await vi.waitFor(() => expect(document.querySelector('.ask')).toBeNull(), { timeout: 2000 })
    ;(document.querySelector('[data-testid="toolbar-new-folder"]') as HTMLButtonElement).click()
    const blockedAgain = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="create-blocked"]')
      expect(el, 'the folder button says the same thing').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect((blockedAgain.textContent ?? '').toLowerCase()).toContain('no folder is open')
    expect(moveCalls.current, 'and neither button sent anything').toEqual([])
    expect(errors).toEqual([])
  })

  it('finishes the note it was asked for once a folder has been picked', async () => {
    // The other half of the report: "maybe open the folder as a workspace if nothing is opened yet." The dialog keeps
    // what was typed, so choosing a folder finishes the intention rather than starting it over.
    scenario.current = 'empty'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('button[title^="New note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('button[title^="New note"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="create-blocked"]')).not.toBeNull(), { timeout: 2000 })

    const field = document.querySelector('#rel') as HTMLInputElement
    field.value = 'hello.md'
    field.dispatchEvent(new Event('input', { bubbles: true }))

    picked.current = 'C:\\notes'
    ;(document.querySelector('[data-testid="dialog-open-folder"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(commands).toContain('open_vault'), { timeout: 2000 })

    const submit = (await vi.waitFor(() => {
      const el = document.querySelector('.ask button[type="submit"]')
      expect(el, 'the dialog is still open after picking').not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLButtonElement
    submit.click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toEqual(['create_note']), { timeout: 2000 })
    expect(moveCalls.current[0]).toMatchObject({ cmd: 'create_note', rel: 'hello.md' })
    expect(errors).toEqual([])
  })

  it('shows a refusal even when no folder is open to make room for one', async () => {
    // Whatever refuses, before or after a folder is chosen, the answer belongs above the tools rather than at the
    // bottom of a sidebar whose tree is empty at exactly the time it matters.
    scenario.current = 'empty'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('button[title^="New note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('button[title^="New note"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="create-blocked"]')).not.toBeNull(), { timeout: 2000 })

    picked.current = 'C:\\gone'
    openVaultSays.fails = true
    ;(document.querySelector('[data-testid="dialog-open-folder"]') as HTMLButtonElement).click()

    const said = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="global-problem"]')
      expect(el, 'the refusal is on screen').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(said.textContent).toContain('C:\\gone is not a folder any more')
    expect(errors).toEqual([])
  })

  it('asks for the tree again after making a folder', async () => {
    // Half of "+ folder → nothing happens" was this: `Ok(())` crosses the wire as `null`, and `null` is the window's
    // own marker for "the command failed", so every successful create skipped the refresh that would have shown it.
    scenario.current = 'vault'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('button[title^="New folder"]')).not.toBeNull(), { timeout: 2000 })

    ;(document.querySelector('button[title^="New folder"]') as HTMLButtonElement).click()
    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'ideas'
    field.dispatchEvent(new Event('input', { bubbles: true }))

    commands.length = 0
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toEqual(['create_folder']), { timeout: 2000 })
    await vi.waitFor(() => expect(commands, 'the tree is asked for again').toContain('list_vault'), { timeout: 2000 })
    expect(document.querySelector('.ask'), 'and the dialog closes on a folder that was made').toBeNull()
    expect(errors).toEqual([])
  })

  it('closes the move dialog when the move succeeded', async () => {
    // Same wire shape, same trap: a successful `move_entry` answers null, and the window read that as a failure —
    // leaving the dialog open over a tree that had already changed.
    scenario.current = 'vault'
    const { errors } = await start()

    let row!: HTMLElement
    await vi.waitFor(() => {
      row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
      expect(row, 'the fixture has a note to move').not.toBeNull()
    }, { timeout: 2000 })
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 40, clientY: 90 }))
    const moveItem = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.row-menu [role="menuitem"]')].find((b) => b.textContent === 'Move to…')
      expect(el, 'a note offers a move').not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    moveItem.click()

    const target = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLSelectElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLSelectElement
    const into = [...target.options].map((o) => o.value).filter((v) => v !== '')
    if (into.length === 0) {
      // The vault fixture has no folders, so the destination has to be named instead of chosen.
      const name = document.querySelector('[data-testid="new-folder-name"]') as HTMLInputElement
      name.value = 'archive'
      name.dispatchEvent(new Event('input', { bubbles: true }))
      ;(document.querySelector('[data-testid="create-and-move"]') as HTMLButtonElement).click()
    } else {
      target.value = into[0]
      target.dispatchEvent(new Event('change', { bubbles: true }))
      ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()
    }

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toContain('move_entry'), { timeout: 2000 })
    await vi.waitFor(() => expect(document.querySelector('.ask'), 'a move that worked closes its dialog').toBeNull(), { timeout: 2000 })
    expect(errors).toEqual([])
  })

  it('shows a folder as a folder before anything is put in it', async () => {
    // "The folder in the left sidebar is not good differentiable from files." Everything that marked a folder row was
    // `font-weight: 600`, and the twisty appeared only once the folder had children — so the folder just made looked
    // like nothing had happened, which is exactly what the tester reported.
    scenario.current = 'folders'
    const { errors } = await start()

    let folders!: HTMLElement[]
    await vi.waitFor(() => {
      folders = [...document.querySelectorAll<HTMLElement>('.tree button[data-kind="Folder"]')]
      expect(folders.length).toBe(2)
    }, { timeout: 2000 })

    // Looked up by name rather than by position: the walk's order is its own business, and a positional assertion
    // here would be measuring the fixture.
    const twistyOf = (name: string) =>
      folders
        .find((row) => row.querySelector('.name')?.textContent?.trim() === name)!
        .querySelector('.twisty')
        ?.textContent?.trim() ?? ''
    expect(twistyOf('notes'), 'a folder with things in it opens and closes').toBe('▸')
    expect(twistyOf('ideas'), 'an empty folder still holds its place in the column').toBe('·')

    const rowOf = (name: string) => folders.find((r) => r.querySelector('.name')?.textContent?.trim() === name)!
    expect(rowOf('ideas').textContent).toContain('(empty)')
    expect(rowOf('notes').textContent ?? '', 'a folder with a note in it does not claim to be empty').not.toContain('(empty)')

    // Open the folder that has something in it: a note row must still carry no twisty, or the mark stops meaning
    // "folder" and starts meaning "row".
    rowOf('notes').click()
    const noteRow = (await vi.waitFor(() => {
      const el = document.querySelector('.tree button[data-kind="Note"]')
      expect(el, 'opening a folder shows what is in it').not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLElement
    expect(noteRow.querySelector('.twisty')?.textContent?.trim() ?? '', 'a note has no twisty to confuse').toBe('')
    expect(errors).toEqual([])
  })

  it('makes the note the person asked for, not a file with no extension', async () => {
    // "For creating a file I just entered the name of the file and it just created this — no markdown file." A name
    // without an extension becomes `.md`, because that is what a note is to note-processor.
    scenario.current = 'vault'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('button[title^="New note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('button[title^="New note"]') as HTMLButtonElement).click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'trip plan'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toContain('create_note'), { timeout: 2000 })
    expect(moveCalls.current.find((c) => c.cmd === 'create_note')).toMatchObject({ rel: 'trip plan.md' })
    expect(errors).toEqual([])
  })

  it('keeps an extension that was typed on purpose and says what note-processor will do with it', async () => {
    // Refusing `todo.txt` would be a smaller world for the person who wants it. The window keeps the name and gives up
    // the thing a silent create would hide: it will never be searchable.
    scenario.current = 'vault'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('button[title^="New note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('button[title^="New note"]') as HTMLButtonElement).click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'todo.txt'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toContain('create_note'), { timeout: 2000 })
    expect(moveCalls.current.find((c) => c.cmd === 'create_note')).toMatchObject({ rel: 'todo.txt' })
    const said = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="notice"]')
      expect(el, `the window says what it made. TEXT=${(document.body.textContent ?? '').slice(0, 200)}`).not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(said.textContent).toContain('todo.txt')
    expect(errors).toEqual([])
  })

  it('refuses a name that cannot become a file instead of inventing one', async () => {
    scenario.current = 'vault'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('button[title^="New note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('button[title^="New note"]') as HTMLButtonElement).click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'notes.'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()
    await new Promise((resolve) => setTimeout(resolve, 40))

    expect(moveCalls.current, 'nothing is created').toEqual([])
    const said = document.querySelector('[data-testid="dialog-said"]')
    expect(said, 'and the reason is on screen').not.toBeNull()
    expect(errors).toEqual([])
  })

  it('says which files in a folder note-processor can read as notes', async () => {
    // A tester with "a lot of different file formats" needs this sentence more than any setting: the folder opens, the
    // tree lists everything, and search answers nothing because only `.md` is parsed.
    scenario.current = 'folders'
    const { errors } = await start()

    const line = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="formats-notice"]')
      expect(el, 'the folder says what it holds').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(line.textContent).toContain('.md')
    expect(line.textContent, 'one note, two files that are not notes').toContain('2')
    expect(errors).toEqual([])
  })

  it('makes the note inside the folder that was clicked', async () => {
    // "I cannot select the folder in the left sidebar if I want to create a new file inside the folder." Clicking a
    // folder only ever expanded it, and both toolbar buttons meant "the vault root", whatever was on screen.
    scenario.current = 'folders'
    const { errors } = await start()

    let notes!: HTMLElement
    await vi.waitFor(() => {
      notes = [...document.querySelectorAll<HTMLElement>('.tree button[data-kind="Folder"]')].find((r) =>
        r.textContent?.includes('notes'),
      ) as HTMLElement
      expect(notes, 'the fixture has a folder').not.toBeUndefined()
    }, { timeout: 2000 })

    const noteButton = () => document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement
    expect(noteButton().title, 'before anything is picked, the root is the destination').toContain('the vault root')

    notes.click()
    await vi.waitFor(() =>
      expect((document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement).title).toContain('in notes'),
    )

    noteButton().click()
    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el, 'the dialog says where the note will go').not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    expect(document.querySelector('label[for="rel"]')?.textContent).toContain('in notes')
    // Issue #34: a name is already there, the caret is in the box, and the name is selected so typing replaces it.
    expect(field.value).toBe('Untitled')
    expect(document.activeElement, 'nobody has to click into the box first').toBe(field)
    expect([field.selectionStart, field.selectionEnd]).toEqual([0, 'Untitled'.length])
    field.value = 'standup'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toContain('create_note'), { timeout: 2000 })
    expect(moveCalls.current.find((c) => c.cmd === 'create_note')).toMatchObject({ rel: 'notes/standup.md' })
    expect(errors).toEqual([])
  })

  it('stops treating a folder as the destination when a note is opened', async () => {
    scenario.current = 'folders'
    const { errors } = await start()

    let notes!: HTMLElement
    await vi.waitFor(() => {
      notes = [...document.querySelectorAll<HTMLElement>('.tree button[data-kind="Folder"]')].find((r) =>
        r.textContent?.includes('notes'),
      ) as HTMLElement
      expect(notes, 'the fixture has a folder').not.toBeUndefined()
    }, { timeout: 2000 })
    notes.click()
    await vi.waitFor(() =>
      expect((document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement).title).toContain('in notes'),
    )

    const aNote = (await vi.waitFor(() => {
      const el = document.querySelector('.tree button[data-kind="Note"]')
      expect(el, 'the folder opened and shows its note').not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLElement
    aNote.click()

    await vi.waitFor(() =>
      expect((document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement).title).toContain('the vault root'),
    )
    expect(errors).toEqual([])
  })

  it('shows the folder it made, in the tree, without another command doing it', async () => {
    // Plan §B's promised regression test. "It updated after I created a file" is about the *row*, so asserting that a
    // `list_vault` was asked for is not enough — the row has to be on screen.
    scenario.current = 'folders'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="toolbar-new-folder"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('[data-testid="toolbar-new-folder"]') as HTMLButtonElement).click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'trips'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()

    const row = await vi.waitFor(() => {
      const el = [...document.querySelectorAll<HTMLElement>('.tree button[data-kind="Folder"]')].find(
        (r) => r.querySelector('.name')?.textContent?.trim() === 'trips',
      )
      expect(el, 'the new folder is a row without anything else being asked for').not.toBeUndefined()
      return el!
    }, { timeout: 2000 })
    expect(row.textContent).toContain('(empty)')
    expect(errors).toEqual([])
  })

  it('does not carry a refused name into the next dialog', async () => {
    // The rule this window already holds everywhere else: a dialog says only what is true about *this* intention. A
    // refusal from the previous one, printed above a field nobody has typed in yet, is a stale report beside a fresh
    // question.
    scenario.current = 'vault'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="toolbar-new-note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement).click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'notes.'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="dialog-said"]')).not.toBeNull(), { timeout: 2000 })

    field.value = 'notes'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('.ask')).toBeNull(), { timeout: 2000 })

    ;(document.querySelector('[data-testid="toolbar-new-folder"]') as HTMLButtonElement).click()
    await vi.waitFor(() => expect(document.querySelector('#rel')).not.toBeNull(), { timeout: 2000 })
    expect(document.querySelector('[data-testid="dialog-said"]'), 'a fresh dialog says nothing about an old refusal').toBeNull()
    expect(errors).toEqual([])
  })

  it('stops offering a folder that has been trashed as the destination', async () => {
    // The tooltip is a promise about where the next file goes. After the folder is gone, keeping it means **+ note**
    // silently recreates a directory the person just threw away — and core makes parents, so nothing else stops it.
    scenario.current = 'folders'
    confirmed.current = true
    const { errors } = await start()

    let notes!: HTMLElement
    await vi.waitFor(() => {
      notes = [...document.querySelectorAll<HTMLElement>('.tree button[data-kind="Folder"]')].find(
        (r) => r.querySelector('.name')?.textContent?.trim() === 'notes',
      ) as HTMLElement
      expect(notes, 'the fixture has a folder').not.toBeUndefined()
    }, { timeout: 2000 })
    notes.click()
    await vi.waitFor(() =>
      expect((document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement).title).toContain('in notes'),
    )

    notes.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 30, clientY: 70 }))
    const trash = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.row-menu [role="menuitem"]')].find((b) => b.textContent?.includes('Delete'))
      expect(el, 'a folder offers deleting itself').not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    trash.click()
    const confirm = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('button')].find((b) => b.textContent === 'Trash it')
      expect(el, 'and asks first').not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    confirm.click()

    await vi.waitFor(
      () => expect((document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement).title).toContain('the vault root'),
      { timeout: 2000 },
    )
    expect(errors).toEqual([])
  })

  it('does not hand an editor to a file its own tree calls an image', async () => {
    // `+ note` keeps an extension typed on purpose, and used to open whatever came back: an empty `photo.png` in an
    // editable CodeMirror, where Ctrl+S would write prose into a file Jott labels Image and note-processor never parses.
    scenario.current = 'vault'
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="toolbar-new-note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('[data-testid="toolbar-new-note"]') as HTMLButtonElement).click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    field.value = 'photo.png'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(moveCalls.current.map((c) => c.cmd)).toContain('create_note'), { timeout: 2000 })
    expect(moveCalls.current.find((c) => c.cmd === 'create_note')).toMatchObject({ rel: 'photo.png' })
    // The notice is the settle point. Asserting before Svelte has flushed is how this test managed to pass for the
    // wrong reason once already: `close` was still disabled because nothing had re-rendered yet.
    const said = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="notice"]')
      expect(el, 'the window says what it made').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(said.textContent).toContain('.md')

    expect(document.querySelector('[data-testid="note-menu"]'), 'nothing was opened, so there is nothing to close').toBeNull()
    expect(commands, 'and no read was asked for on a file the tree calls an image').not.toContain('read_note')
    expect(errors).toEqual([])
  })

  it('keeps a name when a rename is refused', async () => {
    // The rule this diff states twice: closing on a failure says "done" about something that was not done.
    scenario.current = 'vault'
    const { errors } = await start()

    let row!: HTMLElement
    await vi.waitFor(() => {
      row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
      expect(row, 'the fixture has a note').not.toBeNull()
    }, { timeout: 2000 })
    row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 40, clientY: 90 }))
    const rename = await vi.waitFor(() => {
      const el = [...document.querySelectorAll('.row-menu [role="menuitem"]')].find((b) => b.textContent?.includes('Rename'))
      expect(el, 'a note offers a rename').not.toBeUndefined()
      return el as HTMLButtonElement
    }, { timeout: 2000 })
    rename.click()

    const field = (await vi.waitFor(() => {
      const el = document.querySelector('#rel') as HTMLInputElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })) as HTMLInputElement
    renameCommands.current = [{ taken: true }]
    field.value = 'taken.md'
    field.dispatchEvent(new Event('input', { bubbles: true }))
    ;(document.querySelector('.ask button[type="submit"]') as HTMLButtonElement).click()

    await new Promise((resolve) => setTimeout(resolve, 60))
    const stillOpen = document.querySelector('#rel') as HTMLInputElement | null
    expect(stillOpen, 'a refused rename keeps its dialog').not.toBeNull()
    expect(stillOpen!.value, 'and the name that was typed').toBe('taken.md')
    expect(errors).toEqual([])
  })

  it('offers versions once, and says where to get git when there is none', async () => {
    scenario.current = 'vault'
    historyStub.status = historyFixture({
      git: { ...historyFixture().git, found: false, path: null, version: null, source: null, problem: 'git is not installed on this computer, or Jott cannot find it' },
      existing: 'unknown',
    })
    const { errors, app } = await start()

    const hint = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="history-hint"]')
      expect(el, 'a folder without versions hears about them once').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(hint.textContent).toContain('once git is installed')
    ;(document.querySelector('[data-testid="history-hint-open"]') as HTMLButtonElement).click()

    const section = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="history-offer"]')
      expect(el, 'Settings says what git would add').not.toBeNull()
      return el!.closest('fieldset')!
    }, { timeout: 2000 })
    expect(section.textContent).toContain('https://git-scm.com/downloads')
    expect(section.textContent).toContain('winget install --id Git.Git')
    expect(section.querySelector('[data-testid="git-check"]'), 'and finds it again without a restart').not.toBeNull()
    expect(document.querySelector('[data-testid="history-hint"]')).toBeNull()

    // Said once: a new window over the same storage does not say it again.
    unmount(app)
    await start()
    await vi.waitFor(() => expect(commands).toContain('history_status'), { timeout: 2000 })
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(document.querySelector('[data-testid="history-hint"]')).toBeNull()
    expect(errors).toEqual([])
  })

  it('restores an earlier version of the open note through core and reloads it', async () => {
    scenario.current = 'vault'
    historyStub.status = historyFixture({ enabled: true, layout: 'inVault', lastVersionAtMs: 1_700_000_000_000 })
    const { errors } = await start()

    let row!: HTMLElement
    await vi.waitFor(() => {
      row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
      expect(row, 'the fixture has a note').not.toBeNull()
    }, { timeout: 2000 })
    row.click()
    const versions = await vi.waitFor(() => {
      if (document.querySelector('[data-testid="note-menu"]')) noteMenu()
      const el = document.querySelector('[data-testid="editor-versions"]') as HTMLButtonElement | null
      expect(el, 'a folder with history offers the note’s versions beside it').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    versions.click()

    const version = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="version-row"]') as HTMLButtonElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })
    version.click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="versions-diff"]')?.textContent).toContain('an older line'), {
      timeout: 2000,
    })
    const reads = commands.filter((c) => c === 'read_note').length
    ;(document.querySelector('[data-testid="version-restore"]') as HTMLButtonElement).click()

    await vi.waitFor(() => expect(document.querySelector('[data-testid="versions"]'), 'the panel closes once it is done').toBeNull(), {
      timeout: 2000,
    })
    expect(historyStub.restored).toHaveLength(1)
    expect(historyStub.restored[0]).toMatchObject({ id: 'a'.repeat(40), versionRel: 'inbox.md' })
    expect(commands.filter((c) => c === 'read_note').length, 'the editor re-reads what core wrote').toBeGreaterThan(reads)
    expect(errors).toEqual([])
  })

  it('closes the versions panel on Escape and leaves the note open behind it', async () => {
    scenario.current = 'vault'
    historyStub.status = historyFixture({ enabled: true, layout: 'inVault' })
    const { errors } = await start()
    await vi.waitFor(() => expect(document.querySelector('.tree button[data-kind="Note"]')).not.toBeNull(), { timeout: 2000 })
    ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).click()
    const versions = await vi.waitFor(() => {
      if (document.querySelector('[data-testid="note-menu"]')) noteMenu()
      const el = document.querySelector('[data-testid="editor-versions"]') as HTMLButtonElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })
    versions.click()
    const panel = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="versions"]') as HTMLElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })

    panel.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('[data-testid="versions"]')).toBeNull(), { timeout: 2000 })
    expect(document.querySelector('[data-testid="note-menu"]'), 'one press, one thing: the note stays').not.toBeNull()
    expect(errors).toEqual([])
  })

  it('offers a way to close the note beside the note itself', async () => {
    // A control belongs where the thing it acts on is: close sits in the note's own menu, above the text.
    scenario.current = 'vault'
    const { errors } = await start()

    let row!: HTMLElement
    await vi.waitFor(() => {
      row = document.querySelector('.tree button[data-kind="Note"]') as HTMLElement
      expect(row, 'the fixture has a note').not.toBeNull()
    }, { timeout: 2000 })
    row.click()

    await vi.waitFor(() => expect(document.querySelector('[data-testid="note-menu"]')).not.toBeNull(), { timeout: 2000 })
    expect(document.querySelector('[data-testid="note-name"]')?.textContent).toContain('inbox')
    noteMenu()
    const close = document.querySelector('[data-testid="editor-close"]') as HTMLButtonElement
    expect(close, 'the pane holding the note offers to close it').not.toBeNull()

    close.click()
    await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).toBeNull(), { timeout: 2000 })
    expect(document.querySelector('[data-testid="note-menu"]'), 'nothing open, nothing to close').toBeNull()
    expect(errors).toEqual([])
  })

  it('puts note-processor’s number beside the row it ranked', async () => {
    // The ask was "a similarity score beside each file". What np sends is a fused *rank* score, not a percentage, so
    // the row prints np's own figure and says what it is — and shows the cosine only on the rows where vectors ran.
    widening.on = true
    const { errors } = await start()

    const box = searchBox()
    box.value = 'grand'
    box.dispatchEvent(new Event('input', { bubbles: true }))

    const row = await vi.waitFor(() => {
      const el = document.querySelector('.hit-path')?.closest('button') as HTMLButtonElement | undefined
      // `toBeTruthy`, not `not.toBeNull()`: optional chaining hands back `undefined` when the row is missing, and
      // `undefined` is not null — a waitFor written that way succeeds on the first tick and awaits nothing.
      expect(el, 'the widened search answers').toBeTruthy()
      return el!
    }, { timeout: 2000 })

    expect(row.textContent).toContain('0.0164') // three significant figures of np's own figure, unconverted
    expect(row.textContent).toContain('meaning 0.82') // its `cosine`, because this fixture had vectors
    const score = row.querySelector('[data-testid="hit-score"]') as HTMLElement
    expect(score.title).toContain('not a percentage')
    expect(score.textContent).not.toContain('%')
    // A `title` is a mouse affordance. The row's accessible name has to carry the same warning, or a screen reader
    // announces "0.0164" as if it were a score worth comparing — which is exactly the misreading.
    const button = row.closest('button') as HTMLButtonElement
    expect(button.getAttribute('aria-label') ?? '').toContain('not a percentage')

    // `widening.on` is reset in beforeEach, where every switch gets reset — a mid-test failure must not leak it.
    expect(errors).toEqual([])
  })

  it('says nothing about meanings when note-processor compared none', async () => {
    scenario.current = 'vault'
    const { errors } = await start()

    const box = searchBox()
    box.value = 'grandmother'
    box.dispatchEvent(new Event('input', { bubbles: true }))

    const row = await vi.waitFor(() => {
      const el = document.querySelector('.hit-path')?.closest('button') as HTMLButtonElement | undefined
      expect(el, 'the keyword search answers').toBeTruthy()
      return el!
    }, { timeout: 2000 })

    // The fixture's `cosine` is null — vectors never ran. "meaning 0" would be a statement about a measurement nobody
    // took, which is the mistake this row refuses to make.
    expect(row.textContent).not.toContain('meaning')
    expect(row.querySelector('[data-testid="hit-score"]')?.textContent).toBe('0.0161')
    expect(errors).toEqual([])
  })

  it('shows a model dot that says which of six things is true', async () => {
    // "A green dot when the embedding model is active" is three states in one sentence — configured, downloaded, and
    // used by this folder — and the tester deserves to tell them apart. Each comes from a different fact: np's settings
    // file, np's `models.list`, and Jott's own per-file markers.
    modelStatus.current = { provider: 'local-model', modelId: 'embeddinggemma-2', present: true, bytesTotal: 309855456 }
    scenario.current = 'indexed'
    const { errors } = await start()

    const dot = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="model-dot"]') as HTMLButtonElement | null
      expect(el, 'the status line carries the model state').not.toBeNull()
      return el!
    }, { timeout: 2000 })

    // The fixture's one note carries the `Embedded` marker, so the count travels from the tree's own stamps into the
    // sentence — singular, because a label that says "1 notes" is its own bug report.
    await vi.waitFor(() => expect(dot.getAttribute('aria-label') ?? '').toContain('1 note in this folder has vectors'), {
      timeout: 2000,
    })
    expect(dot.dataset.state).toBe('active')

    // Clicking it goes where the choice lives now.
    dot.click()
    await vi.waitFor(() => expect(document.querySelector('[data-testid="settings-prefix"]')).not.toBeNull(), {
      timeout: 2000,
    })
    expect(errors).toEqual([])
  })

  it('never draws an unanswered question as switched off', async () => {
    // The mistake this exists to prevent: np did not answer, the dot went grey, and a person with 296 MiB of weights
    // on their disk was told their embeddings were off.
    modelStatus.current = { provider: 'local-model', modelId: 'embeddinggemma-2', present: null, bytesTotal: 309855456 }
    scenario.current = 'vault'
    const { errors } = await start()

    const dot = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="model-dot"]') as HTMLButtonElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })

    await vi.waitFor(() => expect(dot.getAttribute('aria-label') ?? '').toContain('did not answer'), { timeout: 2000 })
    expect(dot.dataset.state).toBe('unknown')
    expect(dot.getAttribute('aria-label') ?? '').not.toContain('switched off')
    expect(errors).toEqual([])
  })

  it('names the download a waiting dot is waiting for', async () => {
    modelStatus.current = { provider: 'local-model', modelId: 'embeddinggemma-2', present: false, bytesTotal: 309855456 }
    scenario.current = 'vault'
    const { errors } = await start()

    const dot = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="model-dot"]') as HTMLButtonElement | null
      expect(el).not.toBeNull()
      return el!
    }, { timeout: 2000 })

    await vi.waitFor(() => expect(dot.getAttribute('aria-label') ?? '').toContain('296 MiB'), { timeout: 2000 })
    expect(dot.dataset.state).toBe('waiting')
    expect(errors).toEqual([])
  })



  it('shows a strip nobody can miss while np is fetching the model, with np’s own bytes', async () => {
    // The tester asked twice for something they could not overlook, and was right: a 295 MB download ran with no
    // bar and no words. So the fact gets a strip across the note pane rather than one more word in the corner —
    // and the numbers are np's marker figures, quoted, not Jott's estimate of anything.
    modelStatus.current = {
      provider: 'local-model',
      modelId: 'embeddinggemma-2',
      present: false,
      bytesTotal: 309855456,
      downloading: { modelId: 'embeddinggemma-2', bytesDone: 184550345, bytesTotal: 309855456 },
    }
    scenario.current = 'vault'
    const { errors } = await start()

    // Svelte flushes state writes on its own microtask, so the strip appears a tick after np answers. Waiting for
    // it is what a person's eye does too; asserting synchronously would only test the scheduler.
    const banner = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="download-banner"]')
      expect(el, 'the strip that says a download is running').not.toBeNull()
      return el!
    }, { timeout: 2000 })
    expect(banner!.textContent).toContain('downloading embeddinggemma-2 · 176 of 295 MiB')
    const bar = banner!.querySelector('[data-testid="download-bar"]') as HTMLProgressElement | null
    expect(bar, 'a determinate bar, because np announced a size').not.toBeNull()
    expect(bar!.value).toBe(184550345)
    expect(bar!.max).toBe(309855456)
    expect(errors).toEqual([])
  })

  it('draws no download strip when np reports no marker', async () => {
    // `downloading: null` is "no fetch, or nobody answered" — either way the window has no business showing a bar.
    modelStatus.current = {
      provider: 'local-model',
      modelId: 'embeddinggemma-2',
      present: true,
      bytesTotal: 309855456,
      downloading: null,
    }
    scenario.current = 'indexed'
    const { errors } = await start()

    expect(document.querySelector('[data-testid="download-banner"]')).toBeNull()
    expect(errors).toEqual([])
  })

  it('draws no dot and asks nothing about a model before a folder is open', async () => {
    // A first-run window has no vault, so core refuses `embeddings_status` — and the dot must simply not be there,
    // rather than reading "embeddings off" over a machine where nobody has ever been asked. The stub refuses the way
    // core does, so deleting App's guard shows up here instead of on somebody's first screen.
    scenario.current = 'empty'
    const { errors } = await start()

    expect(document.querySelector('[data-testid="model-dot"]')).toBeNull()
    expect(commands).not.toContain('embeddings_status')
    expect(document.querySelector('[data-testid="global-problem"]'), 'a refused question is not a problem to report')
      .toBeNull()
    expect(errors).toEqual([])
  })

  it('asks note-processor about its model once per opened folder', async () => {
    // Deliberately asked on every folder open, unlike the consent offer (which stays lazy): a status light has to be
    // able to say "on" as well as "not bought yet", and it goes to the reader connection so it cannot queue behind an
    // embed. That costs the second np child at folder-open — so the same ruling that made the offer lazy still has to
    // hold for everything else: one ask per folder, not one per keystroke, re-list, or event.
    scenario.current = 'vault'
    modelStatus.current = { provider: 'local-model', modelId: 'embeddinggemma-2', present: true, bytesTotal: 309855456 }
    const { errors } = await start()

    await vi.waitFor(() => expect(document.querySelector('[data-testid="model-dot"]')).not.toBeNull(), { timeout: 2000 })
    const asked = () => commands.filter((c) => c === 'embeddings_status').length
    expect(asked()).toBe(1)

    // Typing a query…
    const box = searchBox()
    box.value = 'kumquat'
    box.dispatchEvent(new Event('input', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelector('.hit-path')).not.toBeNull(), { timeout: 2000 })

    // …and a pass finishing. That one *is* allowed to ask again: a finished pass is exactly what puts a model's bytes
    // into np's models directory, and watching a light stay amber through a download it just completed is the failure
    // mode the dot would otherwise be known for. Pinned as an exception so it stays deliberate rather than accidental.
    handlers.get('ingest://event')?.({ embedded: { rel: 'inbox.md', model: 'embeddinggemma-2' } })
    await vi.waitFor(() => expect(asked()).toBe(2), { timeout: 2000 })

    // Typing after that adds nothing.
    box.value = 'kumquats'
    box.dispatchEvent(new Event('input', { bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 300))
    expect(asked(), 'the second np child should not be asked about on every keystroke').toBe(2)
    expect(errors).toEqual([])
  })

  it('shows retrieval’s answer at once, then lets the ranking model reorder it', async () => {
    // Reranking is on by default and is a *second* step: np loads its ranking model per request, so the list must not
    // wait for it. Opening the folder asks where the model stands and downloads nothing: that is Settings → Models'.
    scenario.current = 'vault'
    rerankStub.on = true
    const { errors } = await start()
    await vi.waitFor(() => expect(commands).toContain('reranker_status'), { timeout: 2000 })
    expect(commands, 'opening a folder never starts a download').not.toContain('prepare_reranker')

    const box = searchBox()
    box.value = 'kaffee'
    box.dispatchEvent(new Event('input', { bubbles: true }))
    await vi.waitFor(
      () => expect(document.querySelector('[data-testid="rerank-line"]')?.textContent).toContain('top 2 reordered'),
      { timeout: 2000 },
    )

    expect(searchCalls.map((call) => call.rerank), 'retrieval first, then the ranking step').toEqual([false, true])
    const paths = [...document.querySelectorAll('.hit-path')].map((el) => el.getAttribute('data-path'))
    expect(paths, 'the reordered list replaces the first one').toEqual(['bills.md', 'coffee.md'])
    expect(document.querySelector('[data-testid="hit-rerank"]')?.textContent).toContain('moved up from #2')
    // The figures run with the rows: the model's own scores, highest first.
    const figures = [...document.querySelectorAll('[data-testid="hit-score"]')].map((el) => el.textContent?.trim())
    expect(figures).toEqual(['model 4.2', 'model -0.6'])

    // Issue #34: the summary says what moved, and the search's own order is one click away — no second request.
    expect(document.querySelector('[data-testid="rerank-line"]')?.textContent).toContain('bills.md moved from #2 to #1')
    const asked = searchCalls.length
    const toggle = () => document.querySelector('[data-testid="rerank-toggle"]') as HTMLButtonElement
    toggle().click()
    await vi.waitFor(() => expect([...document.querySelectorAll('.hit-path')].map((el) => el.getAttribute('data-path'))).toEqual(['coffee.md', 'bills.md']))
    expect(toggle().textContent?.trim()).toBe('show the reordered list')
    toggle().click()
    await vi.waitFor(() => expect([...document.querySelectorAll('.hit-path')].map((el) => el.getAttribute('data-path'))).toEqual(['bills.md', 'coffee.md']))
    expect(searchCalls.length, 'both lists were already here').toBe(asked)
    expect(errors).toEqual([])
  })

  it('neither reranks nor fetches the model once reranking is switched off', async () => {
    localStorage.setItem('jott.search.rerank', '0')
    scenario.current = 'vault'
    rerankStub.on = true
    const { errors } = await start()

    const box = searchBox()
    box.value = 'kaffee'
    box.dispatchEvent(new Event('input', { bubbles: true }))
    await vi.waitFor(() => expect(document.querySelectorAll('.hit-path').length).toBe(2), { timeout: 2000 })
    await new Promise((resolve) => setTimeout(resolve, 300))

    expect(searchCalls.map((call) => call.rerank)).toEqual([false])
    expect(commands, 'a model nobody wants is not downloaded').not.toContain('prepare_reranker')
    expect(document.querySelector('[data-testid="rerank-line"]')).toBeNull()
    expect(errors).toEqual([])
  })

  it('drops a model answer that arrived after the folder changed', async () => {
    // Folder A is configured and its `models.list` has to start a child, so it answers late. Folder B names no
    // provider and answers from its settings file at once. If A's late reply is allowed to land last, the bar reads
    // "model ready" over a vault with nothing configured — and because the window already recorded B as asked, nothing
    // re-asks until an ingest event or a consent answer happens to come along.
    scenario.current = 'vault'
    extraRecent.current = 'D:\\other'
    modelStatus.current = { provider: 'local-model', modelId: 'embeddinggemma-2', present: true, bytesTotal: 309855456 }
    slowStatus.on = true
    const { errors } = await start()

    // A's request is in flight. Switch folders while it is still out there.
    await vi.waitFor(() => expect(commands).toContain('embeddings_status'), { timeout: 2000 })
    modelStatus.current = { provider: null, modelId: null, present: null, bytesTotal: null }

    openRecentFolder('D:\\other')

    // B answers at once from its own settings file, so the bar reads *off* — and A's answer, asked about a folder that
    // is no longer on screen, is still in flight. It lands after this point: without the guard it overwrites B with
    // "model ready", which is what the assertion below catches (checked by deleting the guard, not by hoping).
    await vi.waitFor(() => expect(document.querySelector('[data-testid="model-dot"]')?.getAttribute('data-state')).toBe('off'), {
      timeout: 2000,
    })
    expect(commands.filter((c) => c === 'embeddings_status').length, 'the switch asked about the new folder').toBe(2)

    // Wait past A's delay: this is the moment a stale answer would land.
    await new Promise((resolve) => setTimeout(resolve, 600))
    const dot = document.querySelector('[data-testid="model-dot"]') as HTMLButtonElement
    expect(dot.getAttribute('data-state'), 'a late answer about another folder landed').toBe('off')
    expect(dot.getAttribute('aria-label') ?? '').not.toContain('model ready')

    slowStatus.on = false
    extraRecent.current = null
    expect(errors).toEqual([])
  })


  it('names the matching choice in the corner, the moment Settings changes it', async () => {
    // The tester's words: "I click on settings and change the bullet point to Words only and I close it — in the
    // down left corner the 'meanings on' is not updating." It was not stale: that dot answers a different question
    // (are the weights here, does this folder have vectors) than the one Settings asks. The fix is to show the
    // choice itself where the eye went to check it, and to stop the dot from using words that sound like a claim
    // about search.
    localStorage.removeItem(MODE_KEY)
    const first = await start()

    const corner = () => document.querySelector('[data-testid="search-mode"]')?.textContent?.trim() ?? ''
    expect(corner(), 'an untouched window searches both ways, and says so').toBe('Both')

    const button = document.querySelector('button[aria-label="Settings"]') as HTMLButtonElement | null
    expect(button, 'the header offers settings').not.toBeNull()
    button!.click()
    const radio = await vi.waitFor(() => {
      const el = document.querySelector('[data-testid="mode-keyword"]') as HTMLInputElement | null
      expect(el, 'the panel carries the matching choice').not.toBeNull()
      return el!
    }, { timeout: 2000 })

    radio.checked = true
    radio.dispatchEvent(new Event('change', { bubbles: true }))
    await vi.waitFor(() => expect(localStorage.getItem(MODE_KEY)).toBe('keyword'))
    expect(corner(), 'the corner moves with the choice, without a relaunch').toBe('Words only')

    // And it is storage doing it, not a panel that happens to still be mounted.
    unmount(first.app)
    await start()
    expect(corner()).toBe('Words only')
  })

  describe('the first-start card about models', () => {
    it('says the embedding model is highly recommended and the ranking model optional, once', async () => {
      localStorage.removeItem('jott.modelsIntroSeen')
      scenario.current = 'vault'
      const { errors } = await start()
      const card = await vi.waitFor(() => {
        const el = document.querySelector('[data-testid="models-intro"]')
        expect(el).not.toBeNull()
        return el as HTMLElement
      }, { timeout: 2000 })
      expect(card.textContent).toContain('highly recommended')
      expect(card.textContent).toContain('optional')
      expect(commands, 'the card downloads nothing by itself').not.toContain('download_embedding_model')

      ;(card.querySelector('[data-testid="models-intro-open"]') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(document.querySelector('[data-testid="settings-models"]')).not.toBeNull(), { timeout: 2000 })
      expect(document.querySelector('[data-testid="models-intro"]')).toBeNull()
      expect(localStorage.getItem('jott.modelsIntroSeen')).toBe('1')
      expect(document.querySelector('[data-testid="model-reranker"]'), 'the ranking model has its own row').not.toBeNull()
      expect(errors).toEqual([])
    })

    it('is not shown to somebody whose embeddings are already on', async () => {
      localStorage.removeItem('jott.modelsIntroSeen')
      embeddingStub.status = { ...embeddingStub.fresh(), present: true, enabled: true }
      scenario.current = 'vault'
      await start()
      await vi.waitFor(() => expect(commands).toContain('embedding_model'), { timeout: 2000 })
      await new Promise((resolve) => setTimeout(resolve, 50))
      expect(document.querySelector('[data-testid="models-intro"]')).toBeNull()
    })
  })

  describe('the embedding server', () => {
    const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null
    const type = (id: string, value: string) => {
      const input = q(id) as HTMLInputElement
      input.value = value
      input.dispatchEvent(new Event('input', { bubbles: true }))
      mounted?.flush()
    }

    it('asks once before a folder’s notes go to the server, naming the host and where it is', async () => {
      scenario.current = 'vault'
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      handlers.get('ingest://event')?.({ needsServerConsent: { host: 'box.lan:8080', place: 'network' } })
      const card = await vi.waitFor(() => {
        expect(q('server-consent')).not.toBeNull()
        return q('server-consent')!
      })
      expect(card.textContent).toContain('box.lan:8080 (on your network)')
      expect(card.textContent).toContain('words only')
      expect(serverStub.calls.map((c) => c.cmd), 'showing the card allows nothing').not.toContain('embed_server_allow')

      q('server-consent-allow')!.click()
      await vi.waitFor(() => expect(serverStub.calls.map((c) => c.cmd)).toContain('embed_server_allow'))
      await vi.waitFor(() => expect(q('server-consent')).toBeNull())
      expect(errors).toEqual([])
    })

    it('tests the server, fills in the width, keeps the token apart, and uses it on Save', async () => {
      // The report this answers: the server was saved, never switched on, and the window kept saying the embedding
      // model was not downloaded. Saving with "use this server" ticked is now what switches it on.
      scenario.current = 'vault'
      const { errors } = await start()
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: ',', ctrlKey: true, bubbles: true }))
      await vi.waitFor(() => expect(q('settings-nav-endpoints')).not.toBeNull(), { timeout: 2000 })
      q('settings-nav-endpoints')!.click()
      mounted?.flush()
      await vi.waitFor(() => expect(q('server-base-url')).not.toBeNull())
      expect((q('server-use') as HTMLInputElement).checked, 'a server nobody set up yet starts ticked').toBe(true)

      type('server-base-url', 'http://box.lan:8080/v1')
      type('server-model', 'qwen3-embedding')
      type('server-token', 's3cret')
      q('server-test')!.click()
      await vi.waitFor(() => expect(q('server-test-result')?.textContent).toContain('1024 wide'))
      expect((q('server-dim') as HTMLInputElement).value).toBe('1024')
      const test = serverStub.calls.find((c) => c.cmd === 'embed_server_test')!
      expect(test.args).toEqual({ base: 'http://box.lan:8080/v1', model: 'qwen3-embedding', token: 's3cret' })

      q('endpoints-save')!.click()
      mounted?.flush()
      await vi.waitFor(() => expect(serverStub.calls.map((c) => c.cmd)).toContain('embed_server_use'))
      const saved = serverStub.calls.find((c) => c.cmd === 'embed_server_save')!
      expect(saved.args.settings).toEqual({ baseUrl: 'http://box.lan:8080/v1', model: 'qwen3-embedding', dim: 1024, prefixDoc: '', prefixQuery: '' })
      expect(JSON.stringify(saved.args), 'the token never travels with the settings').not.toContain('s3cret')
      expect(serverStub.calls.find((c) => c.cmd === 'embed_server_set_token')?.args).toEqual({ token: 's3cret' })
      expect(serverStub.calls.find((c) => c.cmd === 'embed_server_use')?.args).toEqual({ on: true })

      // Switched on, and the folder is asked right there, naming the host, before any note goes to it.
      const ask = await vi.waitFor(() => {
        expect(q('server-allow-card')).not.toBeNull()
        return q('server-allow-card')!
      })
      expect(ask.textContent).toContain('box.lan:8080 (on your network)')
      expect(serverStub.calls.map((c) => c.cmd)).not.toContain('embed_server_allow')
      q('server-allow')!.click()
      await vi.waitFor(() => expect(serverStub.calls.map((c) => c.cmd)).toContain('embed_server_allow'))
      await vi.waitFor(() => expect(q('server-state')?.textContent).toContain('In use'))
      expect(errors).toEqual([])
    })

    it('offers the server that is set up, not a download, when meaning search is off', async () => {
      serverStub.view = {
        ...serverStub.fresh(),
        settings: { baseUrl: 'https://api.example.com/v1', model: 'qwen3-embedding', dim: 1024, prefixDoc: '', prefixQuery: '' },
        ready: true,
        host: 'api.example.com',
        place: 'internet',
      }
      scenario.current = 'vault'
      incompleteSettings.current = true
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      ingest({ disabled: { key: 'embeddings.provider', modelId: null, hint: null } })

      const card = await vi.waitFor(() => {
        expect(q('consent-card')).not.toBeNull()
        return q('consent-card')!
      }, { timeout: 2000 })
      expect(card.textContent).toContain('an embedding server is set up (qwen3-embedding at api.example.com (on the internet))')
      expect(card.textContent).not.toContain('not downloaded')
      expect(document.querySelector('.side')?.textContent, 'the sidebar names the need, not "Needs your answer"').toContain('Embedding server not in use')

      q('consent-use-server')!.click()
      await vi.waitFor(() => expect(serverStub.calls.map((c) => c.cmd)).toContain('embed_server_allow'))
      expect(serverStub.calls.find((c) => c.cmd === 'embed_server_use')?.args).toEqual({ on: true })
      await vi.waitFor(() => expect(document.querySelector('.side')?.textContent).not.toContain('Embedding server not in use'))
      expect(errors).toEqual([])
    })
  })
  describe('the chat', () => {
    const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null
    const ctrlL = () => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'l', ctrlKey: true, bubbles: true, cancelable: true }))
      mounted?.flush()
    }
    const ready = () => {
      chatStub.status = {
        ...chatStub.status,
        settings: { ...chatStub.unset, baseUrl: 'http://localhost:1234/v1', model: 'qwen3' },
        ready: true,
      }
    }
    async function openVaultWithChat() {
      scenario.current = 'vault'
      await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      ctrlL()
      await vi.waitFor(() => expect(q('chat-panel')).not.toBeNull())
    }
    async function ask(question: string) {
      const input = (await vi.waitFor(() => {
        const box = q('chat-input') as HTMLTextAreaElement
        expect(box.disabled).toBe(false)
        return box
      })) as HTMLTextAreaElement
      input.value = question
      input.dispatchEvent(new Event('input', { bubbles: true }))
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
      mounted?.flush()
    }

    it('opens with Ctrl+L or the top-bar button, closes the same way, and remembers', async () => {
      await openVaultWithChat()
      expect(q('toggle-chat')?.getAttribute('aria-pressed')).toBe('true')
      // Opening the panel lets np load its models while the question is typed, not while it is answered.
      await vi.waitFor(() => expect(chatStub.warms).toBe(1))
      expect(localStorage.getItem('jott.chatOpen')).toBe('1')
      ctrlL()
      expect(q('chat-panel')).toBeNull()
      q('toggle-chat')!.click()
      mounted?.flush()
      expect(q('chat-panel')).not.toBeNull()
      expect(commands).not.toContain('chat_send')
    })

    it('sends a person with no server set up to the chat settings', async () => {
      await openVaultWithChat()
      const setup = await vi.waitFor(() => {
        const card = q('chat-setup')
        expect(card).not.toBeNull()
        return card!
      })
      expect((q('chat-input') as HTMLTextAreaElement).disabled).toBe(true)
      ;(setup.querySelector('button') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(q('settings-endpoints')).not.toBeNull())
    })

    it('asks before any note text leaves, then streams the answer with the notes it used', async () => {
      ready()
      await openVaultWithChat()
      await ask('Where is my inbox?')

      const consent = await vi.waitFor(() => {
        const card = q('chat-consent')
        expect(card).not.toBeNull()
        return card!
      })
      expect(consent.textContent).toContain('localhost:1234 (on this computer)')
      expect(document.querySelectorAll('[data-testid="chat-entry"]')).toHaveLength(0)

      q('chat-allow')!.click()
      await vi.waitFor(() => expect(q('chat-used')).not.toBeNull())
      expect(chatStub.allowedHosts).toEqual([['localhost:1234']])
      expect(chatStub.sent.at(-1)).toMatchObject({ question: 'Where is my inbox?', mode: 'hybrid' })
      // The person's clock travels with the question, so "yesterday" means their yesterday.
      expect(chatStub.sent.at(-1)?.clock).toEqual({ offsetMinutes: -new Date().getTimezoneOffset(), zone: expect.any(String) })
      const answer = document.querySelector('[data-role="assistant"]') as HTMLElement
      expect(answer.dataset.state).toBe('done')
      expect(answer.textContent).toContain('It is in inbox.md.')
      expect(q('chat-steps')?.textContent).toContain('searched “inbox” · 1 note')

      const inline = answer.querySelector('.md [data-testid="chat-link"]') as HTMLButtonElement
      expect(inline.dataset.rel).toBe('inbox.md')
      inline.click()
      await vi.waitFor(() => expect(commands).toContain('read_note'))
      await vi.waitFor(() => expect(q('note-name')?.textContent).toContain('inbox'))
    })

    it('puts the question back when the folder is not allowed yet', async () => {
      ready()
      await openVaultWithChat()
      await ask('Not yet')
      await vi.waitFor(() => expect(q('chat-consent')).not.toBeNull())
      q('chat-deny')!.click()
      mounted?.flush()
      expect(q('chat-consent')).toBeNull()
      expect((q('chat-input') as HTMLTextAreaElement).value).toBe('Not yet')
      expect(chatStub.allowedHosts).toEqual([])
    })

    it('stops an answer that is still being written', async () => {
      ready()
      chatStub.allowed = true
      chatStub.hold = true
      await openVaultWithChat()
      await ask('Slow one')
      const stop = await vi.waitFor(() => {
        const button = q('chat-stop')
        expect(button).not.toBeNull()
        return button!
      })
      stop.click()
      await vi.waitFor(() => expect((document.querySelector('[data-role="assistant"]') as HTMLElement).dataset.state).toBe('stopped'))
      expect(chatStub.stops).toBe(1)
      expect(q('chat-send')).not.toBeNull()
    })

    it('says why an answer failed and what to do about it', async () => {
      ready()
      chatStub.allowed = true
      chatStub.fail = { kind: 'unauthorized', message: 'The server refused the token' }
      await openVaultWithChat()
      await ask('Hello?')
      await vi.waitFor(() => expect(q('chat-error')?.textContent).toBe('The server refused the token. Check the token in Settings → Endpoints.'))
    })

    it('starts over on New chat', async () => {
      ready()
      chatStub.allowed = true
      await openVaultWithChat()
      await ask('One')
      await vi.waitFor(() => expect(document.querySelectorAll('[data-testid="chat-entry"]')).toHaveLength(2))
      q('chat-new')!.click()
      await vi.waitFor(() => expect(document.querySelectorAll('[data-testid="chat-entry"]')).toHaveLength(0))
      expect(chatStub.resets).toBe(1)
    })

    it('Escape in the chat leaves the note open', async () => {
      ready()
      await openVaultWithChat()
      ;(document.querySelector('.tree button') as HTMLButtonElement | null)?.click()
      await vi.waitFor(() => expect(q('note-name')).not.toBeNull())
      const input = q('chat-input') as HTMLTextAreaElement
      input.focus()
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
      mounted?.flush()
      expect(q('note-name')).not.toBeNull()
      expect(q('chat-panel')).not.toBeNull()
    })

    it('offers itself in the palette', async () => {
      scenario.current = 'vault'
      await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      runCommand('chat')
      await vi.waitFor(() => expect(q('chat-panel')).not.toBeNull())
    })

    it('stops an answer when the panel is closed, so no change waits for a question nobody can see', async () => {
      ready()
      chatStub.allowed = true
      chatStub.hold = true
      await openVaultWithChat()
      await ask('Slow one')
      await vi.waitFor(() => expect(q('chat-stop')).not.toBeNull())
      ctrlL()
      expect(q('chat-panel')).toBeNull()
      await vi.waitFor(() => expect(chatStub.stops).toBe(1))
    })

    it('keeps the shared token safe while a switch to one token each is not saved yet', async () => {
      chatStub.shared = { shared: true, sharedSaved: true, secretError: null }
      chatStub.status = { ...chatStub.status, chatTokenSaved: true }
      scenario.current = 'vault'
      await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      runCommand('settings')
      await vi.waitFor(() => expect(q('settings-nav-endpoints')).not.toBeNull())
      q('settings-nav-endpoints')!.click()
      mounted?.flush()
      await vi.waitFor(() => expect(q('token-mode-each')).not.toBeNull())
      const each = q('token-mode-each') as HTMLInputElement
      each.checked = true
      each.dispatchEvent(new Event('change', { bubbles: true }))
      mounted?.flush()
      expect(q('chat-token'), 'a field for the endpoint’s own token').not.toBeNull()
      expect(q('chat-token-remove'), 'no Remove that would reach the shared token').toBeNull()
    })

    it('saves the server in Settings, keeps the token out of the window, and tests the connection', async () => {
      scenario.current = 'vault'
      await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      runCommand('settings')
      await vi.waitFor(() => expect(q('settings-nav-endpoints')).not.toBeNull())
      q('settings-nav-endpoints')!.click()
      mounted?.flush()
      const section = await vi.waitFor(() => {
        const found = q('settings-endpoints')
        expect(found?.querySelector('[data-testid="chat-base-url"]')).not.toBeNull()
        return found!
      })
      const type = (id: string, value: string) => {
        const field = section.querySelector(`[data-testid="${id}"]`) as HTMLInputElement
        field.value = value
        field.dispatchEvent(new Event('input', { bubbles: true }))
      }
      type('chat-base-url', 'http://localhost:1234/v1')
      type('chat-token', 'sk-local')
      mounted?.flush()

      ;(section.querySelector('[data-testid="chat-test"]') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(section.querySelector('[data-testid="chat-test-result"]')?.textContent).toContain('2 models'))
      expect(chatStub.tests[0]).toEqual({ slot: 'chat', base: 'http://localhost:1234/v1', model: '', token: 'sk-local' })

      type('chat-model', 'qwen3')
      mounted?.flush()
      ;(section.querySelector('[data-testid="endpoints-save"]') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(section.querySelector('[data-testid="endpoints-saved"]')).not.toBeNull())
      expect(chatStub.saved[0]).toMatchObject({ baseUrl: 'http://localhost:1234/v1', model: 'qwen3', useTools: true, writes: 'ask' })
      expect(chatStub.tokens).toEqual([{ slot: 'chat', token: 'sk-local' }])
      expect((section.querySelector('[data-testid="chat-token"]') as HTMLInputElement).value).toBe('')
      expect(section.querySelector('[data-testid="chat-token-saved"]')?.textContent).toBe('A token is saved.')
      expect(document.body.innerHTML).not.toContain('sk-local')
    })

    it('can use one token for every endpoint', async () => {
      scenario.current = 'vault'
      await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      runCommand('settings')
      await vi.waitFor(() => expect(q('settings-nav-endpoints')).not.toBeNull())
      q('settings-nav-endpoints')!.click()
      mounted?.flush()
      await vi.waitFor(() => expect(q('token-mode-shared')).not.toBeNull())
      expect(q('server-token'), 'one field per endpoint until asked otherwise').not.toBeNull()

      const shared = q('token-mode-shared') as HTMLInputElement
      shared.checked = true
      shared.dispatchEvent(new Event('change', { bubbles: true }))
      mounted?.flush()
      expect(q('chat-token'), 'the per-endpoint fields go away').toBeNull()
      const field = q('shared-token') as HTMLInputElement
      field.value = 'one-for-all'
      field.dispatchEvent(new Event('input', { bubbles: true }))
      mounted?.flush()
      q('endpoints-save')!.click()
      await vi.waitFor(() => expect(q('shared-token-saved')).not.toBeNull())
      expect(chatStub.shared.shared).toBe(true)
      expect(chatStub.tokens).toEqual([{ slot: 'shared', token: 'one-for-all' }])
      expect(document.body.innerHTML).not.toContain('one-for-all')
    })

    it('keeps a spinner and a clock on screen while the model works, and asks before it changes a note', async () => {
      ready()
      chatStub.allowed = true
      let finish: (() => void) | null = null
      chatStub.script = (emit) => {
        emit({ type: 'text', text: 'I will look at the file first.' })
        emit({ type: 'step', text: 'read Notes.md' })
        emit({ type: 'approval', text: { id: 7, action: 'create', path: 'ideas/garden.md', summary: 'create ideas/garden.md', removed: null, added: '# Garden' } })
        return new Promise((resolve) => {
          finish = () => {
            emit({ type: 'changed', text: 'ideas/garden.md' })
            resolve({ text: 'Done.', used: ['Notes.md'], changed: ['ideas/garden.md'], toolsRefused: false })
          }
        })
      }
      await openVaultWithChat()
      await ask('Sort my notes')

      // Between steps nothing streams: the panel still says it is working, and the steps stay open to read.
      await vi.waitFor(() => expect(q('chat-working')?.textContent).toContain('Thinking'))
      expect(q('chat-busy'), 'the header says it too').not.toBeNull()
      expect((q('chat-steps') as HTMLDetailsElement).open).toBe(true)

      const card = await vi.waitFor(() => {
        expect(q('chat-approval')).not.toBeNull()
        return q('chat-approval')!
      })
      expect(card.textContent).toContain('Create ideas/garden.md?')
      expect(card.textContent).toContain('# Garden')
      q('chat-approve')!.click()
      await vi.waitFor(() => expect(chatStub.approvals).toEqual([{ id: 7, allow: true, all: false }]))
      await vi.waitFor(() => expect(q('chat-approval')?.dataset.answer).toBe('allowed'))

      const listsBefore = commands.filter((c) => c === 'list_vault').length
      finish!()
      await vi.waitFor(() => expect(q('chat-changed')).not.toBeNull())
      expect(q('chat-working'), 'the indicator goes when the answer is done').toBeNull()
      expect(q('chat-busy')).toBeNull()
      // The model's write never comes back as an outside change, so the chat's own event re-lists the tree.
      await vi.waitFor(() => expect(commands.filter((c) => c === 'list_vault').length).toBeGreaterThan(listsBefore))
    })  })

  describe('views, the toolbar and the OKF panel', () => {
    const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null
    const buffer = () => EditorView.findFromDOM(document.querySelector('.cm-content') as HTMLElement)!.state.doc.toString()

    it('shows the raw markdown beside the rendered note in Split, and a box ticked there ticks the line', async () => {
      scenario.current = 'vault'
      const { errors } = await start()
      await openFromTree('inbox.md')
      const view = EditorView.findFromDOM(document.querySelector('.cm-content') as HTMLElement)!
      view.dispatch({ changes: { from: view.state.doc.length, insert: '\n- [ ] water the kumquat\n' } })

      ;(document.querySelector('[data-view="split"]') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(q('preview')?.querySelector('h1')?.textContent).toBe('Inbox'), { timeout: 2000 })
      expect(document.querySelector('.cm-editor.jott-source'), 'the left half is the raw markdown').not.toBeNull()
      expect(q('preview')!.querySelector('.blk[data-line="1"]'), 'blocks carry their source line').not.toBeNull()
      expect(localStorage.getItem('jott.editor.mode')).toBe('split')

      const box = await vi.waitFor(() => {
        const found = q('preview')!.querySelector('.task-box') as HTMLElement | null
        expect(found).not.toBeNull()
        return found!
      })
      box.dispatchEvent(new MouseEvent('click', { bubbles: true }))
      expect(buffer()).toContain('- [x] water the kumquat')
      expect(errors).toEqual([])
    })

    it('hides the editor in Reading and comes back with Ctrl+Shift+E', async () => {
      scenario.current = 'vault'
      const { errors } = await start()
      await openFromTree('inbox.md')
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'E', ctrlKey: true, shiftKey: true, bubbles: true }))
      await vi.waitFor(() => expect(q('preview')).not.toBeNull(), { timeout: 2000 })
      expect((document.querySelector('.cm') as HTMLElement).hidden, 'the buffer stays, out of sight').toBe(true)
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'E', ctrlKey: true, shiftKey: true, bubbles: true }))
      await vi.waitFor(() => expect(q('preview')).toBeNull())
      expect((document.querySelector('.cm') as HTMLElement).hidden).toBe(false)
      expect(errors).toEqual([])
    })

    it('formats from the toolbar with portable markdown only', async () => {
      scenario.current = 'vault'
      const { errors } = await start()
      await openFromTree('inbox.md')
      selectText(9, 9)
      ;(q('toolbar')!.querySelector('[data-tool="table"]') as HTMLButtonElement).click()
      expect(buffer()).toContain('| Column 1 | Column 2 |\n| --- | --- |')
      ;(q('toolbar')!.querySelector('[data-tool="footnote"]') as HTMLButtonElement).click()
      expect(buffer()).toMatch(/\[\^1\][\s\S]*\n\[\^1\]: $/)
      expect(errors).toEqual([])
    })

    it('makes a plain note an OKF concept without touching its text, and offers to record who changed it', async () => {
      scenario.current = 'vault'
      localStorage.setItem('jott.okfReviewer', 'ana')
      hashedNotes.set('plain.md', '# Inbox\n\nA kumquat tree in the corner.\n')
      extraNodes.list = [{ rel: 'plain.md', kind: 'Note', size: 40, mtimeMs: 1_700_000_000_000, state: 'Embedded' }]
      const { errors } = await start()
      await openFromTree('plain.md')
      expect(q('okf-panel'), 'a plain note has no OKF panel').toBeNull()

      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-fields')).not.toBeNull())
      q('okf-menu-fields')!.click()
      await vi.waitFor(() => expect(q('okf-make')).not.toBeNull())
      expect((q('okf-title') as HTMLInputElement).value, 'the title comes from the note’s heading').toBe('Inbox')
      const type = q('okf-type') as HTMLInputElement
      type.value = 'Idea'
      type.dispatchEvent(new Event('input', { bubbles: true }))
      mounted?.flush()
      q('okf-make-confirm')!.click()

      await vi.waitFor(() => expect(buffer().startsWith('---\ntype: Idea\ntitle: Inbox\ngenerated: { by: "human:ana"')).toBe(true))
      expect(buffer().endsWith('---\n\n# Inbox\n\nA kumquat tree in the corner.\n'), 'the body is byte for byte what it was').toBe(true)
      await vi.waitFor(() => expect(q('okf-kind')?.textContent).toBe('Idea'), { timeout: 2000 })
      expect(editorStub.calls.find((c) => c.cmd === 'okf_make_concept')?.args.author).toBe('ana')

      // A change to the concept, saved: the window offers — and only offers — to record who changed it.
      const view = EditorView.findFromDOM(document.querySelector('.cm-content') as HTMLElement)!
      view.dispatch({ changes: { from: view.state.doc.length, insert: 'More.\n' }, userEvent: 'input.type' })
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true }))
      await vi.waitFor(() => expect(q('okf-stamp-offer')).not.toBeNull(), { timeout: 3000 })
      expect(editorStub.calls.some((c) => c.cmd === 'okf_stamp_generated'), 'nothing recorded without asking').toBe(false)
      q('okf-stamp')!.click()
      await vi.waitFor(() => expect(editorStub.calls.some((c) => c.cmd === 'okf_stamp_generated')).toBe(true))
      await vi.waitFor(() => expect(q('okf-stamp-offer')).toBeNull())
      expect(buffer(), 'the person is recorded as who changed it last').toContain('generated: { by: "human:ana", at: "2026-12-15T07:00:00Z" }')
      // The stamp is a change like any other; it saves the usual way.
      await vi.waitFor(() => expect(q('save-word')?.dataset.phase).toBe('saved'), { timeout: 4000 })
      expect(errors).toEqual([])
    }, 15000)

    it('lets OKF fields record verified when making a concept and shows generated and verified history on existing concepts', async () => {
      scenario.current = 'vault'
      localStorage.removeItem('jott.okfReviewer')
      hashedNotes.set('plain.md', '# Policy\n\nExpense limit is 100 EUR.\n')
      hashedNotes.set(
        'existing.md',
        [
          '---',
          'type: Metric',
          'title: Net Revenue',
          'generated: { by: reference_agent/gemini-2.5-pro, at: "2026-09-02T10:00:00Z" }',
          'verified:',
          '  - { by: "human:jsmith", at: "2026-08-25T09:00:00Z" }',
          '  - { by: "process:finance-nightly", at: "2026-09-03T02:00:00Z" }',
          '---',
          '',
          '# Net Revenue',
          '',
        ].join('\n'),
      )
      extraNodes.list = [
        { rel: 'plain.md', kind: 'Note', size: 35, mtimeMs: 1_700_000_000_000, state: 'Embedded' },
        { rel: 'existing.md', kind: 'Note', size: 220, mtimeMs: 1_700_000_000_000, state: 'Embedded' },
      ]
      const { errors } = await start()

      // 1. Plain note: OKF -> OKF fields shows generated preview & optional verified tick (requires a name when ticked).
      await openFromTree('plain.md')
      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-fields')).not.toBeNull())
      q('okf-menu-fields')!.click()
      await vi.waitFor(() => expect(q('okf-make')).not.toBeNull())
      const type = q('okf-type') as HTMLInputElement
      type.value = 'Policy'
      type.dispatchEvent(new Event('input', { bubbles: true }))
      const verifyBox = q('okf-make-verify') as HTMLInputElement
      verifyBox.checked = true
      verifyBox.dispatchEvent(new Event('change', { bubbles: true }))
      mounted?.flush()
      expect((q('okf-make-confirm') as HTMLButtonElement).disabled, 'cannot mark verified without a name').toBe(true)
      const who = q('okf-reviewer') as HTMLInputElement
      who.value = 'jsmith'
      who.dispatchEvent(new Event('input', { bubbles: true }))
      mounted?.flush()
      expect((q('okf-make-confirm') as HTMLButtonElement).disabled).toBe(false)
      q('okf-make-confirm')!.click()
      await vi.waitFor(() => expect(buffer()).toContain('verified: { by: "human:jsmith", at: "2026-12-15T06:00:00Z" }'))
      expect(buffer()).toContain('generated: { by: "human:jsmith", at: "2026-12-15T06:00:00Z" }')
      await vi.waitFor(() => expect(q('okf-generated-summary')?.textContent).toContain('human:jsmith'))
      expect(q('okf-tier')?.textContent).toContain('human:jsmith')

      // 2. Existing concept: OKF -> OKF fields opens provenance showing generated + current and historical verified entries.
      await openFromTree('existing.md')
      await vi.waitFor(() => expect(q('okf-generated-summary')?.textContent).toContain('reference_agent/gemini-2.5-pro'))
      expect(q('okf-tier')?.textContent).toContain('process:finance-nightly')
      expect(q('okf-tier')?.textContent).toContain('reviewed before the last change')
      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-fields')).not.toBeNull())
      q('okf-menu-fields')!.click()
      await vi.waitFor(() => expect(q('okf-provenance')).not.toBeNull())
      expect(q('okf-generated')?.textContent).toContain('reference_agent/gemini-2.5-pro')
      expect(q('okf-generated')?.textContent).toContain('2026-09-02T10:00:00Z')
      const items = [...document.querySelectorAll('[data-testid="okf-verified-item"]')] as HTMLElement[]
      expect(items).toHaveLength(2)
      expect(items[0].textContent).toContain('human:jsmith')
      expect(items[0].dataset.current).toBe('false')
      expect(items[1].textContent).toContain('process:finance-nightly')
      expect(items[1].dataset.current).toBe('true')

      // Adding a fresh human verification keeps earlier entries as history and promotes the concept to human-reviewed.
      q('okf-review-inline')!.click()
      await vi.waitFor(() => expect(document.querySelectorAll('[data-testid="okf-verified-item"]')).toHaveLength(3))
      expect(buffer()).toContain('human:jsmith')
      expect(buffer()).toContain('process:finance-nightly')
      expect(q('okf-tier')?.dataset.tier).toBe('human-reviewed')
      expect(errors).toEqual([])
    }, 15000)
  })

  describe('converting a note to OKF', () => {
    const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null

    it('asks before the note leaves, shows both versions, and replaces the note only when told', async () => {
      localStorage.removeItem('jott.okfReviewer')
      chatStub.status = {
        ...chatStub.status,
        settings: { ...chatStub.unset, baseUrl: 'https://api.example.com/v1', model: 'qwen3' },
        ready: true,
        host: 'api.example.com',
        place: 'internet',
      } as typeof chatStub.status
      scenario.current = 'vault'
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      // With a folder open the button is there, but only for what needs no note.
      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu')).not.toBeNull())
      expect(q('okf-menu-restructure'), 'no note, nothing to restructure').toBeNull()
      expect(q('okf-menu-import')).not.toBeNull()
      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu')).toBeNull())
      ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(q('note-name')).not.toBeNull())
      const rel = (document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).dataset.rel!

      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-restructure')).not.toBeNull())
      q('okf-menu-restructure')!.click()
      const confirm = await vi.waitFor(() => {
        expect(q('okf-confirm-text')).not.toBeNull()
        return q('okf-confirm-text')!
      })
      expect(confirm.textContent).toContain('to qwen3 at api.example.com (on the internet)')
      expect(chatStub.okf, 'nothing is sent before Convert').toEqual([])

      await vi.waitFor(() => expect((q('okf-convert') as HTMLButtonElement).disabled).toBe(false))
      q('okf-convert')!.click()
      await vi.waitFor(() => expect((q('okf-after') as HTMLTextAreaElement | null)?.value).toContain('type: Idea'))
      expect(chatStub.okf[0]).toMatchObject({ rel, files: expect.arrayContaining([rel]) })
      expect(commands.filter((c) => c === 'save_note'), 'reviewing writes nothing').toEqual([])

      // The person's edits are what gets accepted, and accepting needs the confirmation. Recording a review is a
      // separate choice, and then it needs a stated id.
      const after = q('okf-after') as HTMLTextAreaElement
      after.value = after.value.replace('# Inbox', '# Inbox, checked')
      after.dispatchEvent(new Event('input', { bubbles: true }))
      mounted?.flush()
      expect((q('okf-accept') as HTMLButtonElement).disabled, 'nothing to accept before the review is confirmed').toBe(true)
      const checkbox = q('okf-checked') as HTMLInputElement
      checkbox.checked = true
      checkbox.dispatchEvent(new Event('change', { bubbles: true }))
      mounted?.flush()
      expect(q('okf-reviewer'), 'no review is recorded unless asked for').toBeNull()
      const review = q('okf-also-review') as HTMLInputElement
      review.checked = true
      review.dispatchEvent(new Event('change', { bubbles: true }))
      mounted?.flush()
      expect((q('okf-reviewer') as HTMLInputElement).value, 'the id is never guessed from the computer').toBe('')
      expect((q('okf-accept') as HTMLButtonElement).disabled, 'and not without saying who reviewed it').toBe(true)
      const who = q('okf-reviewer') as HTMLInputElement
      who.value = 'crute'
      who.dispatchEvent(new Event('input', { bubbles: true }))
      mounted?.flush()

      q('okf-accept')!.click()
      await vi.waitFor(() => expect(q('okf-dialog')).toBeNull())
      expect(chatStub.okf).toContainEqual({ accept: 'crute' })
      expect(commands).toContain('save_note')
      expect(localStorage.getItem('jott.okfReviewer'), 'what the person typed is remembered for next time').toBe('crute')
      expect(errors).toEqual([])
    })

    const readyChat = () => {
      chatStub.status = {
        ...chatStub.status,
        settings: { ...chatStub.unset, baseUrl: 'https://api.example.com/v1', model: 'qwen3' },
        ready: true,
        host: 'api.example.com',
        place: 'internet',
      } as typeof chatStub.status
    }
    const type = (id: string, value: string) => {
      const input = q(id) as HTMLInputElement | HTMLTextAreaElement
      input.value = value
      input.dispatchEvent(new Event('input', { bubbles: true }))
      mounted?.flush()
    }

    it('accepts a converted note without recording a review nobody did', async () => {
      readyChat()
      scenario.current = 'vault'
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(q('note-name')).not.toBeNull())
      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-restructure')).not.toBeNull())
      q('okf-menu-restructure')!.click()
      await vi.waitFor(() => expect((q('okf-convert') as HTMLButtonElement | null)?.disabled).toBe(false))
      q('okf-convert')!.click()
      await vi.waitFor(() => expect(q('okf-after')).not.toBeNull())
      const checkbox = q('okf-checked') as HTMLInputElement
      checkbox.checked = true
      checkbox.dispatchEvent(new Event('change', { bubbles: true }))
      mounted?.flush()

      q('okf-accept')!.click()
      await vi.waitFor(() => expect(q('okf-dialog')).toBeNull())
      expect(chatStub.okf).toContainEqual({ accept: null })
      expect(commands).toContain('save_note')
      expect(errors).toEqual([])
    })

    it('creates a bundle in a folder of its own and shows what the check found', async () => {
      scenario.current = 'vault'
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-bundle')).not.toBeNull())
      q('okf-menu-bundle')!.click()
      await vi.waitFor(() => expect(q('okf-bundle-create')).not.toBeNull())
      expect((q('okf-bundle-folder') as HTMLInputElement).value, 'a subfolder, never the vault root').toBe('knowledge')
      type('okf-bundle-title', 'Team knowledge')
      type('okf-bundle-description', 'How the team works.')
      q('okf-bundle-create-confirm')!.click()
      await vi.waitFor(() => expect(q('okf-bundle')).not.toBeNull())
      expect(okfStub.calls.find((c) => c.cmd === 'okf_bundle_init')?.args).toEqual({
        bundle: { folder: 'knowledge', title: 'Team knowledge', description: 'How the team works.', license: null },
      })

      q('okf-bundle-check')!.click()
      await vi.waitFor(() => expect(q('okf-bundle-summary')).not.toBeNull())
      expect(q('okf-bundle-summary')!.textContent).toContain('1 error')
      expect(q('okf-bundle-dialog')!.textContent, 'paths are shown inside the bundle').toContain('notes/a.md:3')
      expect(errors).toEqual([])
    })

    it('imports a document: reads it here, asks before it leaves, and writes only the concepts kept', async () => {
      readyChat()
      okfStub.bundles.push({ rel: 'knowledge', okfVersion: '0.3', title: 'Team knowledge', description: null, license: null })
      picked.current = 'C:\\docs\\Policy.docx'
      scenario.current = 'vault'
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-import')).not.toBeNull())
      q('okf-menu-import')!.click()
      await vi.waitFor(() => expect((q('okf-import-bundle') as HTMLSelectElement | null)?.value).toBe('knowledge'))
      q('okf-import-add')!.click()
      await vi.waitFor(() => expect(q('okf-import-files')?.textContent).toContain('Policy.docx'))
      q('okf-import-read')!.click()
      await vi.waitFor(() => expect(q('okf-import-confirm-text')).not.toBeNull())
      expect(q('okf-import-confirm-text')!.textContent).toContain('qwen3 at api.example.com (on the internet)')
      expect(okfStub.calls.some((c) => c.cmd === 'okf_import_propose'), 'nothing is sent before Send').toBe(false)

      q('okf-import-send')!.click()
      await vi.waitFor(() => expect(document.querySelectorAll('[data-testid="okf-import-concept"]').length).toBe(2))
      const takes = [...document.querySelectorAll('[data-testid="okf-import-take"]')] as HTMLInputElement[]
      expect(takes.map((t) => t.checked), 'a concept that already exists is not ticked').toEqual([true, false])
      expect(q('okf-import-grounding')?.textContent).toContain('1 unsupported')
      expect(okfStub.calls.find((c) => c.cmd === 'okf_import_propose')?.args).toMatchObject({ request: { bundle: 'knowledge' } })

      q('okf-import-write')!.click()
      await vi.waitFor(() => expect(q('okf-import-dialog')).toBeNull())
      const write = okfStub.calls.find((c) => c.cmd === 'okf_import_write')!.args as { accepted: { bundle: string; concepts: { path: string }[] } }
      expect(write.accepted.bundle).toBe('knowledge')
      expect(write.accepted.concepts.map((c) => c.path)).toEqual(['notes/travel.md'])
      expect(errors).toEqual([])
    })

    it('files a converted note into a bundle subfolder and archives the raw original', async () => {
      readyChat()
      scenario.current = 'vault'
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })
      const noteBtn = document.querySelector('.tree button[data-kind="Note"]') as HTMLButtonElement
      const sourceRel = noteBtn.dataset.rel!
      noteBtn.click()
      await vi.waitFor(() => expect(q('note-name')).not.toBeNull())

      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-restructure')).not.toBeNull())
      q('okf-menu-restructure')!.click()
      await vi.waitFor(() => expect((q('okf-convert') as HTMLButtonElement | null)?.disabled).toBe(false))
      q('okf-convert')!.click()
      await vi.waitFor(() => expect(q('okf-destination')).not.toBeNull())

      type('okf-dest-path', 'meetings/call-summary.md')
      const checkbox = q('okf-checked') as HTMLInputElement
      checkbox.checked = true
      checkbox.dispatchEvent(new Event('change', { bubbles: true }))
      mounted?.flush()

      q('okf-file-bundle')!.click()
      await vi.waitFor(() => expect(q('okf-dialog')).toBeNull())
      const filed = okfStub.calls.find((c) => c.cmd === 'okf_file_into_bundle')?.args as {
        request: { sourceRel: string; bundle: string; conceptPath: string; archiveOriginal: boolean }
      }
      expect(filed.request).toMatchObject({
        sourceRel,
        bundle: 'knowledge',
        conceptPath: 'meetings/call-summary.md',
        archiveOriginal: true,
      })
      expect(errors).toEqual([])
    })

    it('clusters loose notes into a bundle while leaving today’s daily note unticked by default', async () => {
      readyChat()
      okfStub.looseNotes.push(
        { rel: 'call-anna.md', title: 'Call with Anna', words: 42, isConcept: false, isTodayDaily: false },
        { rel: 'daily/2026-12-22.md', title: 'Today', words: 18, isConcept: false, isTodayDaily: true },
      )
      scenario.current = 'vault'
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelector('.tree')).not.toBeNull(), { timeout: 2000 })

      q('convert-okf')!.click()
      await vi.waitFor(() => expect(q('okf-menu-cluster')).not.toBeNull())
      q('okf-menu-cluster')!.click()
      await vi.waitFor(() => expect(q('okf-cluster-notes')).not.toBeNull())

      const checks = [...document.querySelectorAll('[data-testid="okf-cluster-note-check"]')] as HTMLInputElement[]
      expect(checks.map((c) => [c.dataset.rel, c.checked])).toEqual([
        ['call-anna.md', true],
        ['daily/2026-12-22.md', false],
      ])

      q('okf-cluster-next')!.click()
      await vi.waitFor(() => expect(q('okf-cluster-confirm-text')).not.toBeNull())
      expect(q('okf-cluster-confirm-text')!.textContent).toContain('1 note from this folder to qwen3 at api.example.com')
      expect(okfStub.calls.some((c) => c.cmd === 'okf_cluster_propose'), 'nothing sent before Cluster notes').toBe(false)

      q('okf-cluster-send')!.click()
      await vi.waitFor(() => expect(q('okf-cluster-concept')).not.toBeNull())
      q('okf-cluster-write')!.click()
      await vi.waitFor(() => expect(q('okf-cluster-dialog')).toBeNull())

      const writeCall = okfStub.calls.find((c) => c.cmd === 'okf_cluster_write')!.args as {
        accepted: { bundle: string; archiveOriginals: boolean; concepts: { path: string; sourceRels: string[] }[] }
      }
      expect(writeCall.accepted.bundle).toBe('knowledge')
      expect(writeCall.accepted.archiveOriginals).toBe(true)
      expect(writeCall.accepted.concepts).toMatchObject([{ path: 'projects/data-platform.md', sourceRels: ['call-anna.md'] }])
      expect(errors).toEqual([])
    })
  })

  describe('usability, navigation, backlinks, relinking, and vault images', () => {
    const q = (id: string) => document.querySelector(`[data-testid="${id}"]`) as HTMLElement | null

    it('opens in-note Find on Ctrl+F when a note is open, counts matches, and dismisses on Escape', async () => {
      scenario.current = 'vault'
      const { errors } = await start()
      ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).click()
      await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })

      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true, bubbles: true, cancelable: true }))
      await vi.waitFor(() => expect(q('find-bar')).not.toBeNull(), { timeout: 2000 })
      const input = q('find-in-note-input') as HTMLInputElement
      input.value = 'kumquat'
      input.dispatchEvent(new Event('input', { bubbles: true }))
      await vi.waitFor(() => expect(q('find-count')?.textContent?.trim()).toBe('1 of 1'))

      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      await vi.waitFor(() => expect(q('find-bar')).toBeNull())
      expect(document.querySelector('.cm > .cm-editor'), 'note stays open after closing find bar').not.toBeNull()
      expect(errors).toEqual([])
    })

    it('navigates Back and Forward across notes and pins a reference note beside the editor', async () => {
      scenario.current = 'vault'
      extraNodes.list = [{ rel: 'family.md', kind: 'Note', size: 42, mtimeMs: 1_700_000_000_200, state: 'Embedded' }]
      const { errors } = await start()
      await vi.waitFor(() => expect(document.querySelectorAll('.tree button[data-kind="Note"]').length).toBe(2), { timeout: 2000 })

      const rows = [...document.querySelectorAll('.tree button[data-kind="Note"]')] as HTMLElement[]
      rows[0].click()
      await vi.waitFor(() => expect(q('note-name')?.textContent).toContain('family'))
      q('pin-note')!.click()
      await vi.waitFor(() => expect(q('pinned-pane')).not.toBeNull())

      rows[1].click()
      await vi.waitFor(() => expect(q('note-name')?.textContent).toContain('inbox'))
      expect((q('nav-back') as HTMLButtonElement).disabled).toBe(false)

      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', altKey: true, bubbles: true, cancelable: true }))
      await vi.waitFor(() => expect(q('note-name')?.textContent).toContain('family'))
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', altKey: true, bubbles: true, cancelable: true }))
      await vi.waitFor(() => expect(q('note-name')?.textContent).toContain('inbox'))
      expect(errors).toEqual([])
    })

    it('surfaces backlinks from links.list and offers safe link rewriting on move', async () => {
      scenario.current = 'vault'
      usabilityStub.links = {
        indexed: true,
        incoming: [{ src: 'journal.md', line: 4, kind: 'wiki', target: 'inbox', snippet: 'See [[inbox]] for details' }],
        outgoing: [{ dst: null, line: 2, kind: 'wiki', target: 'missing-target' }],
        unresolved: [{ src: 'inbox.md', line: 2, kind: 'wiki', target: 'missing-target', snippet: '[[missing-target]]' }],
      }
      usabilityStub.relinkPlan = {
        from: 'inbox.md',
        to: 'archive/inbox.md',
        edits: [
          {
            id: 'journal.md:4:4',
            src: 'journal.md',
            line: 4,
            colStart: 4,
            colEnd: 13,
            before: '[[inbox]]',
            after: '[[archive/inbox]]',
            ambiguous: false,
            snippet: 'See [[inbox]]',
          },
        ],
      }
      const { errors } = await start()
      ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).click()
      await vi.waitFor(() => expect(q('backlinks-panel')).not.toBeNull(), { timeout: 2000 })
      expect(q('backlinks-toggle')?.textContent).toContain('1 backlink')
      expect(q('backlinks-toggle')?.textContent).toContain('1 unresolved')

      // Trigger Move to… -> archive
      noteMenu()
      ;(q('editor-move') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(document.querySelector('[data-testid="new-folder-name"]')).not.toBeNull())
      const folderInput = document.querySelector('[data-testid="new-folder-name"]') as HTMLInputElement
      folderInput.value = 'archive'
      folderInput.dispatchEvent(new Event('input', { bubbles: true }))
      ;(document.querySelector('[data-testid="create-and-move"]') as HTMLButtonElement).click()

      await vi.waitFor(() => expect(q('relink-dialog')).not.toBeNull(), { timeout: 2000 })
      ;(q('relink-update-all') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(q('relink-dialog')).toBeNull())
      expect(usabilityStub.appliedRelinks).toHaveLength(1)
      expect(errors).toEqual([])
    })

    it('drops an image into assets/, renders local images in preview, searches images/#tags explicitly, and reports skipped images calmly', async () => {
      scenario.current = 'vault'
      hashedNotes.set('inbox.md', '# Inbox\n\n![Kestrel diagram](assets/kestrel.png)\n')
      usabilityStub.extras = {
        images: [
          {
            rel: 'assets/kestrel.png',
            name: 'kestrel.png',
            size: 1024,
            mtimeMs: 1_700_000_000_000,
            altTexts: ['Kestrel diagram'],
            linkedNotes: ['inbox.md'],
          },
        ],
        tags: [{ tag: 'ornithology', count: 1, notes: ['inbox.md'] }],
      }
      const { errors } = await start()
      ;(document.querySelector('.tree button[data-kind="Note"]') as HTMLElement).click()
      await vi.waitFor(() => expect(document.querySelector('.cm > .cm-editor')).not.toBeNull(), { timeout: 2000 })

      // Switch to Split view and verify the local vault image hydrates into an <img> with a blob: URL!
      ;(document.querySelector('[data-view="split"]') as HTMLButtonElement).click()
      await vi.waitFor(() => {
        const img = document.querySelector('.preview img.vault-preview-img') as HTMLImageElement | null
        expect(img).not.toBeNull()
        expect(img!.src).toContain('blob:')
      }, { timeout: 2000 })

      // Drop a PNG file onto the editor -> saved into `assets/` and inserted into the markdown buffer.
      const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
      const droppedFile = new File([pngBytes], 'Gate Sketch.png', { type: 'image/png' })
      const dropEvent = new Event('drop', { bubbles: true, cancelable: true }) as DragEvent
      Object.defineProperty(dropEvent, 'dataTransfer', {
        value: {
          types: ['Files'],
          files: [droppedFile],
          items: [{ kind: 'file', getAsFile: () => droppedFile }],
          getData: () => '',
        },
      })
      document.querySelector('section.editor')!.dispatchEvent(dropEvent)
      await vi.waitFor(() => expect(usabilityStub.savedImages.length).toBe(1), { timeout: 2000 })
      await vi.waitFor(() => {
        const view = EditorView.findFromDOM(document.querySelector('.cm-content') as HTMLElement)!
        expect(view.state.doc.toString()).toContain('![Gate Sketch](assets/Gate-Sketch.png)')
      })

      // Search explicitly for Images and #Tags in Ctrl+P palette.
      const box = searchBox()
      ;(document.querySelector('[data-scope="images"]') as HTMLButtonElement).click()
      box.value = 'Kestrel'
      box.dispatchEvent(new Event('input', { bubbles: true }))
      await vi.waitFor(() => expect(document.querySelector('[data-image-rel="assets/kestrel.png"]')).not.toBeNull())

      ;(document.querySelector('[data-scope="tags"]') as HTMLButtonElement).click()
      box.value = 'orni'
      box.dispatchEvent(new Event('input', { bubbles: true }))
      await vi.waitFor(() => expect(document.querySelector('[data-testid="palette-tag-row"]')?.textContent).toContain('#ornithology'))
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))

      // Emit an EmbedReport where images were skipped (text-only model) and verify StatusPopover explains it calmly.
      const emit = handlers.get('ingest://event')!
      emit({
        embedded: {
          model: 'qwen-embed',
          chunks_seen: 2,
          current: 2,
          embedded: 2,
          refused_budget: 0,
          busy_gap: 0,
          errors: 0,
          images_seen: 1,
          images_embedded: 0,
          images_refused: 1,
          images_pruned: 0,
          images_unchecked: 0,
          images_sweep_ran: true,
          image_refusals: [{ path: 'assets/kestrel.png', class: 'vision-unavailable' }],
          verification: 'self-consistent',
          offline: false,
          fetched: null,
        },
      } satisfies IngestEvent)
      ;(q('status-item') as HTMLButtonElement).click()
      await vi.waitFor(() => expect(q('image-embed-summary')?.textContent).toContain('1 image skipped during embedding'))
      expect(errors).toEqual([])
    })
  })
})
