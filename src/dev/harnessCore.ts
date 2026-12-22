//! `invoke`, faked. Aliased over `@tauri-apps/api/core` by `vite.uiharness.config.ts`, so the production import path is
//! untouched and every return value below is checked against the same types the real commands are typed with — a field
//! renamed on one side fails `npm run check` here rather than showing up as `undefined` in somebody's window.

import type { DiagnosticsSnapshot, TraceEvent } from '../lib/diagnostics'
import type {
  AboutInfo,
  ConsentHelp,
  ConsentOffer,
  ConsentOutcome,
  EmbedReport,
  HistoryStatus,
  ModelStatus,
  NodeEntry,
  NoteContent,
  RegistryInfo,
  RenameOutcome,
  RerankerStatus,
  ScanReport,
  SearchHit,
  SearchResults,
  VaultListing,
  Version,
  WriteResult,
  Item,
  TodayOutcome,
  ChatStatus,
  ChatTurn,
  EmbedServerView,
} from '../lib/ipc'
import { localDay } from '../lib/today'
import type { FieldEdit } from '../lib/ipc'
import { fakeMakeConcept, fakeOkfFields, fakeRender, fakeSetFields, fakeStampGenerated, fakeVerify } from './fakeEditor'
import { bus, fixtureVault, listing, scenarioFrom, vault, type Scenario } from './harnessState'

const scenario: Scenario = scenarioFrom(typeof location === 'undefined' ? '' : location.search)
const started = Date.now()

// The harness provides the desktop commands in memory, so mount the editor rather than the launch instructions.
export function isTauri(): boolean { return true }

function later<T>(value: T, ms = 40): Promise<T> {
  return new Promise((resolve) => setTimeout(() => resolve(value), ms))
}

/** np's own arithmetic, kept honest: `score` is reciprocal-rank fusion of the two rankings, not a similarity. */
function search(query: string, prefix: boolean, mode: string, rerank = false): SearchResults {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  const scored: { file: (typeof vault.files)[number]; kwRank: number; semRank: number | null; exact: boolean }[] = []
  for (const file of vault.files) {
    if (file.kind !== 'Note') continue
    const hay = file.text.toLowerCase()
    const hitsWord = words.every((w) => (prefix ? hay.includes(w) : new RegExp(`\\b${w}\\b`).test(hay)))
    if (!hitsWord) continue
    const exact = words.every((w) => new RegExp(`\\b${w}\\b`).test(hay))
    scored.push({ file, kwRank: scored.length + 1, semRank: mode === 'semantic' ? scored.length + 1 : null, exact })
  }
  const hits: SearchHit[] = scored.map((s) => ({
    path: s.file.rel,
    snippet: s.file.text.split('\n').find((l) => l.trim() && !l.startsWith('#'))?.trim() ?? null,
    kind: 'note',
    score: 1 / (60 + (s.kwRank ?? 99)) + (s.semRank === null ? 0 : 1 / (60 + s.semRank)),
    bm25: -0.51 + 0.1 * (s.kwRank ?? 0),
    cosine: s.semRank === null ? null : 0.82 - 0.03 * s.semRank,
    matchedExactly: mode === 'semantic' && !s.exact ? null : s.exact,
    rerankScore: null,
    rerankRankBefore: null,
    rerankRankAfter: null,
  }))
  const widened = prefix ? words.filter((w) => !hits.some((h) => h.matchedExactly === true)) : []
  // The ranking model, faked as "reverse the top five": enough to see rows move and their marks appear.
  let rerankInfo: SearchResults['rerank'] = { ran: false, reason: 'disabled', notice: null, candidates: 0 }
  if (rerank && reranker.present !== true) {
    rerankInfo = {
      ran: false,
      reason: 'unavailable',
      notice: 'rerank was requested and could not run: the reranker `bge-reranker-v2-m3` is not installed',
      candidates: 0,
    }
  } else if (rerank && hits.length > 0) {
    const n = Math.min(5, hits.length)
    const top = hits.slice(0, n).map((hit, index) => ({ ...hit, rerankRankBefore: index + 1 }))
    // np returns the reordered rows highest model score first; the fake keeps that, or the window looks wrong for a
    // reason the real backend never gives it.
    top.reverse().forEach((hit, index) => {
      hit.rerankRankAfter = index + 1
      hit.rerankScore = 1.5 - index
    })
    hits.splice(0, n, ...top)
    rerankInfo = { ran: true, reason: null, notice: null, candidates: n }
  }
  return {
    hits,
    mode: mode === 'semantic' ? 'hybrid' : 'keyword',
    vectors: mode === 'semantic',
    offline: false,
    reason: null,
    indexed: vault.open,
    keywordUsed: true,
    semanticUsed: mode === 'semantic',
    notice: null,
    prefixUsed: prefix && widened.length > 0,
    prefixTerms: widened,
    rerank: rerankInfo,
  }
}

/** The ranking model on the harness's pretend disk: there in a normal folder, unreachable in `?s=rerank-fail`. */
const reranker: { present: boolean; error: string | null } = { present: scenario !== 'rerank-fail', error: null }
/** Settings → Models' embedding row. A download runs for four seconds so its bar can be watched. */
const embeddingModel = {
  present: scenario !== 'consent' && scenario !== 'empty',
  enabled: scenario !== 'consent' && scenario !== 'empty',
  startedAt: null as number | null,
}
const EMBEDDING_BYTES = 309_855_456
function embeddingStatus() {
  const started = embeddingModel.startedAt
  if (started !== null && Date.now() - started >= 4000) {
    embeddingModel.present = true
    embeddingModel.startedAt = null
  }
  const done = started === null ? null : Math.min(EMBEDDING_BYTES, Math.round(((Date.now() - started) / 4000) * EMBEDDING_BYTES))
  return {
    modelId: 'embeddinggemma-2',
    present: embeddingModel.present,
    bytesTotal: EMBEDDING_BYTES,
    downloading: done === null ? null : { modelId: 'embeddinggemma-2', bytesDone: done, bytesTotal: EMBEDDING_BYTES },
    busy: embeddingModel.startedAt === null ? null : 'fetching',
    error: null,
    enabled: embeddingModel.enabled,
    external: false,
  }
}

function rerankerStatus(): RerankerStatus {
  return {
    supported: true,
    npVersion: '0.7.0',
    modelId: 'bge-reranker-v2-m3',
    present: reranker.present,
    state: reranker.present ? 'present, size matches the pin' : 'absent',
    downloading: null,
    busy: null,
    error: reranker.error,
    manual: {
      url: 'https://huggingface.co/smarttasks/bge-reranker-v2-m3-GGUF/resolve/main/bge-reranker-v2-m3-Q8_0.gguf',
      fileName: 'bge-reranker-v2-m3-Q8_0.gguf',
      sha256: 'd32a877b7266f5275172458616824ce6728502416672052c2da795da3389201e',
      bytes: 635_674_432,
    },
    topN: null,
    topNDefault: 5,
    configPath: '/home/example/.config/note-processor/config.toml',
  }
}

function scanReport(): ScanReport {
  return {
    added: 1,
    modified: 0,
    moved: 0,
    removed: 0,
    unchanged: vault.files.filter((f) => f.kind === 'Note').length - 1,
    skipped: [],
    notes: vault.files.filter((f) => f.kind === 'Note').length,
    unresolved_links: 0,
    unresolved_targets: [],
    index_files: ['INDEX.md'],
    elapsed_ms: 612,
    upgrade_orphans: null,
    merged_notes: null,
    recorded_upgrade_orphans: null,
    recorded_merged_notes: null,
    unindexable: null,
  }
}

function embedReport(): EmbedReport {
  return {
    model: 'mxbai-embed-large',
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
    verification: 'ok',
    offline: false,
    fetched: null,
  }
}

function diagnostics(): DiagnosticsSnapshot {
  const row = (method: string, outcome: string, elapsedMs: number): TraceEvent => ({
    atMs: Date.now(),
    kind: 'request',
    method,
    outcome,
    elapsedMs,
    detail: null,
  })
  return {
    runtime: {
      npVersion: '0.5.1',
      npPath: '/usr/lib/Jott/np/np',
      protocol: 1,
      writer: 'up',
      reader: 'idle',
      dataDir: '/home/example/.local/share/note-processor',
      stateDir: '/home/example/.local/share/jott',
      stateFallback: false,
      logPath: '/home/example/.local/share/jott/logs/jott.jsonl',
      logBytes: 18_402,
      consent: 'granted',
      autoFetch: true,
    },
    recent: [row('search', 'ok', 38), row('scan', 'ok', 612), row('embed', 'ok', 9021)],
    queue: { waiting: 0, heldForConsent: 0, backoff: null, retryInMs: null },
    vault: {
      notes: vault.files.filter((f) => f.kind === 'Note').length,
      embedded: vault.files.filter((f) => f.state === 'Embedded').length,
      indexed: vault.files.filter((f) => f.state === 'Indexed').length,
      waiting: vault.files.filter((f) => f.state === 'Waiting').length,
      refused: 0,
      warnings: vault.warnings.length,
    },
  }
}

/** Bytes for the harness's pretend fetch. Advanced a measured ~24 MiB per reading — np 0.5.1 sent a progress line
    about every 1.1 s at roughly this rate on a fast link — so `?s=indexing` shows what the banner looks like while a
    real download is running, without anybody downloading 295 MB to look at it. */
let harnessFetchBytes = 0

function modelStatus(): ModelStatus {
  if (scenario === 'np-missing') {
    return {
      provider: null,
      downloading: null,
      modelId: null,
      present: null,
      bytesTotal: null,
      configUnreadable: false,
      modelsDirError: null,
    }
  }
  if (scenario === 'indexing') {
    harnessFetchBytes = Math.min(harnessFetchBytes + 25_165_824, 309_855_456)
    return {
      provider: 'local-model',
      downloading: { modelId: 'embeddinggemma-2', bytesDone: harnessFetchBytes, bytesTotal: 309_855_456 },
      modelId: 'embeddinggemma-2',
      present: false,
      bytesTotal: 309_855_456,
      configUnreadable: false,
      modelsDirError: null,
    }
  }
  if (scenario === 'consent') {
    return {
      provider: 'none',
      downloading: null,
      modelId: 'mxbai-embed-large',
      present: false,
      bytesTotal: 309_855_456,
      configUnreadable: false,
      modelsDirError: null,
    }
  }
  return {
    provider: 'local-model',
    downloading: null,
    modelId: 'mxbai-embed-large',
    present: true,
    bytesTotal: 309_855_456,
    configUnreadable: false,
    modelsDirError: null,
  }
}

function opened(): VaultListing {
  if (!vault.files.length) vault.files = fixtureVault()
  vault.open = true
  return listing()
}

/** Versions, faked in memory: `?scenario=no-git` shows the offer; otherwise git is found and history starts off. */
const fakeHistory = { enabled: false, remote: null as string | null, versions: [] as { id: string; at: number; message: string; rel: string; text: string }[] }

function historyStatus(): HistoryStatus {
  const found = scenario !== 'no-git'
  return {
    git: {
      found,
      path: found ? '/usr/bin/git' : null,
      version: found ? '2.53.0' : null,
      source: found ? 'path' : null,
      configured: null,
      problem: found ? null : 'git is not installed on this computer, or Jott cannot find it',
      install: { url: 'https://git-scm.com/downloads', commands: ['sudo apt install git'] },
    },
    enabled: fakeHistory.enabled,
    existing: found ? 'nothing' : 'unknown',
    insideTop: null,
    layout: fakeHistory.enabled ? 'inVault' : null,
    cloud: null,
    identity: { name: 'Example Person', email: 'person@example.com' },
    remote: fakeHistory.remote,
    syncOffered: true,
    quietSecs: 60,
    syncOnOpenClose: false,
    tooLarge: [],
    lastVersionAtMs: fakeHistory.versions.length ? fakeHistory.versions[0].at * 1000 : null,
    pending: false,
    lastSync: null,
    problem: null,
  }
}

function fakeVersion(message: string) {
  for (const file of vault.files.filter((f) => f.kind === 'Note')) {
    fakeHistory.versions.unshift({ id: Math.random().toString(16).slice(2, 12).padEnd(10, '0'), at: Math.floor(Date.now() / 1000), message, rel: file.rel, text: file.text })
  }
}

/** Checkbox rows the way np 0.9.0 reads them: marker, text, an optional `^t-…` at the end, and nesting by indent. */
const TASK = /^(\s*)[-*+] \[( |x|X|-)\] (.*?)(?:\s+\^(t-[0-9a-z]{4,12}))?\s*$/
function harnessItems(): Item[] {
  const out: Item[] = []
  for (const file of vault.files) {
    if (file.kind !== 'Note') continue
    const front = /^---\ndate: (\d{4}-\d{2}-\d{2})/.exec(file.text)?.[1]
    const named = /(?:^|\/)(\d{4}-\d{2}-\d{2})(?:[-_. ]|\.md$)/.exec(file.rel)?.[1]
    const date = front ?? named ?? localDay(new Date(file.mtimeMs ?? Date.now()))
    const dateSource: Item['dateSource'] = front ? 'frontmatter' : named ? 'filename' : 'mtime'
    const stack: { indent: number; line: number }[] = []
    file.text.split('\n').forEach((raw, index) => {
      const text = raw.replace(/\r$/, '')
      if (text.trim() === '') return
      if (text.startsWith('#')) stack.length = 0
      const indent = /^\s*/.exec(text)?.[0].replace(/\t/g, '    ').length ?? 0
      while (stack.length && stack[stack.length - 1].indent >= indent) stack.pop()
      const m = TASK.exec(text)
      if (!m) return
      const marker = m[2]
      const parent = stack[stack.length - 1]
      out.push({
        path: file.rel, title: null, line: index + 1, text: m[3], anchor: m[4] ?? null,
        state: marker === ' ' ? 'open' : marker === '-' ? 'paused' : 'done',
        depth: stack.length, parentLine: parent ? parent.line : null, date, dateSource,
      })
      if (marker === ' ') stack.push({ indent, line: index + 1 })
    })
  }
  return out.sort((a, b) => (a.date !== b.date ? (a.date < b.date ? 1 : -1) : a.path < b.path ? -1 : a.path > b.path ? 1 : a.line - b.line))
}

const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December']
function dayHeading(day: string): string {
  const at = new Date(`${day}T12:00:00Z`)
  return `${WEEKDAYS[at.getUTCDay()]}, ${at.getUTCDate()} ${MONTHS[at.getUTCMonth()]} ${at.getUTCFullYear()}`
}

function addNote(rel: string, text: string) {
  vault.files.push({ rel, kind: 'Note', size: text.length, mtimeMs: Date.now(), state: 'Waiting', text, diskText: text, diskMtime: Date.now() })
}

/** Core's `open_today`, small: carry every open task of the last earlier day's daily notes, tag the untagged
 *  originals, write today's file. */
function harnessOpenToday(today: string): TodayOutcome {
  const rel = `daily/${today}.md`
  if (vault.find(rel)) return { rel, created: false, carriedFrom: null, carried: 0, tagged: 0, untagged: 0 }
  const items = harnessItems()
  const daily = (i: Item) => /^daily\/\d{4}-\d{2}-\d{2}(-.*)?\.md$/.test(i.path) && i.dateSource !== 'mtime'
  const last = items.filter((i) => daily(i) && i.date < today).map((i) => i.date).sort().pop() ?? null
  const carried = last ? items.filter((i) => daily(i) && i.date === last && i.state === 'open') : []
  carried.sort((a, b) => (a.path === b.path ? a.line - b.line : a.path.replace(/\.md$/, '') < b.path.replace(/\.md$/, '') ? -1 : 1))
  let tagged = 0
  const lines: string[] = []
  for (const task of carried) {
    if (!task.anchor) {
      task.anchor = `t-${Math.random().toString(36).slice(2, 8).padEnd(6, '0')}`
      const file = vault.find(task.path)
      if (file) {
        const rows = file.text.split('\n')
        rows[task.line - 1] = `${rows[task.line - 1]} ^${task.anchor}`
        vault.touch(file, rows.join('\n'))
        tagged += 1
      }
    }
    lines.push(`${'  '.repeat(Math.min(task.depth, 1))}- [ ] ${task.text} ^${task.anchor}`)
  }
  const fence = lines.map((l) => `${l}\n`).join('')
  addNote(rel, `---\ndate: ${today}\n---\n# ${dayHeading(today)}\n\n## Today\n<!-- np:todo:start -->\n${fence}<!-- np:todo:end -->\n\n## Notes\n\n`)
  return { rel, created: true, carriedFrom: last, carried: carried.length, tagged, untagged: 0 }
}

/** The chat, faked: a server on this computer that searches the fixture notes and streams an answer citing one. The
 *  first message from a folder asks first, as core does. */
const fakeChat = {
  status: {
    settings: {
      baseUrl: 'http://localhost:1234/v1',
      model: 'qwen3-8b',
      useTools: true,
      notesPerSearch: 8,
      rerankBaseUrl: '',
      rerankModel: '',
      maxRounds: 24,
      writes: 'ask',
    },
    chatTokenSaved: false,
    rerankTokenSaved: false,
    ready: true,
    host: 'localhost:1234',
    place: 'thisComputer',
    secretError: null,
  } as ChatStatus,
  allowed: false,
  timers: [] as ReturnType<typeof setTimeout>[],
  stop: null as (() => void) | null,
  tokens: { shared: false, sharedSaved: false, secretError: null as string | null },
}

/** The embedding server row, faked: nothing set up, on an np that could use one. */
const fakeServer = {
  view: {
    settings: { baseUrl: '', model: '', dim: null, prefixDoc: '', prefixQuery: '' },
    tokenSaved: false,
    ready: false,
    host: null,
    place: null,
    secretError: null,
    inUse: false,
    allowedHere: false,
    npSupports: true,
  } as EmbedServerView,
}

/** A note's name without its folder or `.md`, for the harness's fake OKF title. */
function displayTitle(rel: string): string {
  return rel.slice(rel.lastIndexOf('/') + 1).replace(/\.md$/i, '')
}

function chatAnswer(question: string): Promise<ChatTurn> {
  const words = question.toLowerCase().split(/\W+/).filter((w) => w.length > 3)
  const notes = vault.files.filter((f) => f.kind === 'Note')
  const hit = notes.find((f) => words.some((w) => f.text.toLowerCase().includes(w))) ?? notes[0]
  const line = hit.text.split('\n').find((l) => l.trim() && !l.startsWith('#') && !l.startsWith('---'))?.trim() ?? ''
  const text = `You wrote about this in \`${hit.rel}\`:\n\n- ${line}\n\nNothing else in the folder mentions it.`
  const pieces = text.match(/.{1,12}/gs) ?? [text]
  return new Promise((resolve, reject) => {
    const at = (ms: number, run: () => void) => fakeChat.timers.push(setTimeout(run, ms))
    fakeChat.stop = () => {
      fakeChat.timers.forEach(clearTimeout)
      fakeChat.timers = []
      reject({ kind: 'stopped', message: 'Stopped.' })
    }
    at(50, () => bus.emit('chat://event', { type: 'working', text: `searching “${words[0] ?? question}”` }))
    at(300, () => bus.emit('chat://event', { type: 'step', text: `searched “${words[0] ?? question}” · ${notes.length} notes` }))
    at(700, () => bus.emit('chat://event', { type: 'step', text: `read ${hit.rel}` }))
    pieces.forEach((piece, i) => at(900 + i * 45, () => bus.emit('chat://event', { type: 'text', text: piece })))
    at(950 + pieces.length * 45, () => {
      fakeChat.stop = null
      resolve({ text, used: [hit.rel], toolsRefused: false })
    })
  })
}

/** Commands the window may call. An unknown name throws the way a missing command would, rather than answering null:
 *  a harness that quietly succeeds where core refuses is how a UI bug hides until somebody's real folder. */
export async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const rel = String(args.rel ?? '')
  const answer = ((): unknown => {
    switch (cmd) {
      case 'registry_info': {
        const info: RegistryInfo = {
          recent: vault.open ? [vault.path] : scenario === 'empty' ? [] : ['/home/example/Notes'],
          consent: scenario === 'consent' ? 'undecided' : 'granted',
        }
        return info
      }
      case 'app_info': {
        const info: AboutInfo = {
          jottVersion: '0.0.19',
          np: { found: true, version: '0.5.1', source: 'bundled', path: '/usr/lib/Jott/np/np' },
          dataDir: '/home/example/.local/share/jott',
          logPath: '/home/example/.local/share/jott/logs/jott.jsonl',
          repoUrl: 'https://github.com/Ex-Bot-01/jott',
          releasesUrl: 'https://github.com/Ex-Bot-01/jott/releases',
          docsUrl: 'https://github.com/Ex-Bot-01/jott/blob/main/docs/testing-on-windows.md',
          diagnostics: 'jott 0.0.19 · np 0.5.1 · protocol 1',
        }
        return info
      }
      case 'list_vault':
        if (!vault.open && scenario !== 'empty') return opened()
        if (scenario === 'empty' && !vault.open) throw { kind: 'noVault', message: 'no folder is open' }
        return listing()
      case 'open_vault':
        vault.path = String(args.path ?? vault.path)
        return opened()
      case 'read_note': {
        const file = vault.find(rel)
        if (!file) throw { kind: 'notFound', message: `${rel} is not in this folder` }
        const content: NoteContent = {
          rel,
          text: file.text,
          hash: `h${file.size}`,
          diskHash: `h${file.diskText.length}`,
          diskMtimeMs: file.diskMtime,
          readonly: file.readonly || undefined,
        }
        return content
      }
      case 'save_note': {
        const file = vault.find(rel)
        if (file) vault.touch(file, String(args.text ?? ''))
        const result: WriteResult = { hash: `h${String(args.text ?? '').length}`, mtimeMs: Date.now() }
        return result
      }
      case 'create_note': {
        const name = rel.endsWith('.md') ? rel : `${rel}.md`
        if (!vault.find(name)) vault.files.push({ rel: name, kind: 'Note', size: 0, mtimeMs: Date.now(), state: 'Waiting', text: '', diskText: '', diskMtime: Date.now() })
        return { hash: 'h0', mtimeMs: Date.now() } satisfies WriteResult
      }
      case 'create_folder':
        if (!vault.find(rel)) vault.files.push({ rel, kind: 'Folder', size: 0, mtimeMs: Date.now(), state: null, text: '', diskText: '', diskMtime: Date.now() })
        return undefined
      case 'rename_entry': {
        const from = String(args.from ?? '')
        const to = String(args.to ?? '')
        const file = vault.find(from)
        if (file) file.rel = to
        const outcome: RenameOutcome = { incomingLinks: [] }
        return outcome
      }
      case 'move_entry': {
        const file = vault.find(String(args.from ?? ''))
        if (file) file.rel = String(args.to ?? '')
        return undefined
      }
      case 'delete_entry':
        vault.files = vault.files.filter((f) => f.rel !== rel)
        return `/home/example/.local/share/jott/trash/${rel.split('/').pop()}`
      case 'mirror_buffer':
      case 'discard_mirror':
        return undefined
      case 'list_items': {
        const query = (args.query ?? {}) as { state?: string[]; since?: string; until?: string; prefix?: string; exclude?: string[] }
        const items = harnessItems().filter(
          (i) =>
            (!query.state?.length || query.state.includes(i.state)) &&
            (!query.since || i.date >= query.since) &&
            (!query.until || i.date <= query.until) &&
            (!query.prefix || i.path.startsWith(query.prefix)) &&
            !(query.exclude ?? []).some((p) => i.path.startsWith(p)),
        )
        return { indexed: true, total: items.length, truncated: false, items }
      }
      case 'open_today':
        return harnessOpenToday(String(args.today ?? localDay()))
      case 'new_day_note': {
        const today = String(args.today ?? localDay())
        const title = args.title ? String(args.title) : null
        const slug = title ? title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') : ''
        let name = slug ? `daily/${today}-${slug}.md` : `daily/${today}-2.md`
        for (let n = 2; vault.find(name); n += 1) name = `daily/${today}-${slug ? `${slug}-` : ''}${n}.md`
        addNote(name, `---\ndate: ${today}\n---\n# ${title ? `${title} — ` : ''}${dayHeading(today)}\n\n`)
        return name
      }
      case 'set_task_done': {
        const file = vault.find(rel)
        const rows = file ? file.text.split('\n') : []
        const row = rows[Number(args.line) - 1] ?? ''
        const m = TASK.exec(row)
        if (!file || !m || m[3] !== String(args.text ?? '')) {
          throw { kind: 'changedOnDisk', message: `line ${String(args.line)} of ${rel} no longer says "${String(args.text)}"` }
        }
        rows[Number(args.line) - 1] = row.replace(/\[( |x|X)\]/, args.done ? '[x]' : '[ ]')
        vault.touch(file, rows.join('\n'))
        return { hash: `h${file.text.length}`, mtimeMs: Date.now() } satisfies WriteResult
      }
      case 'search_vault':
        return search(String(args.query ?? ''), Boolean(args.prefix), String(args.mode ?? 'hybrid'), Boolean(args.rerank))
      case 'reranker_status':
        return rerankerStatus()
      case 'prepare_reranker':
        if (scenario === 'rerank-fail' && !reranker.present) {
          // The sentence np 0.7.0 prints behind a TLS-inspecting proxy, measured.
          reranker.error = 'could not open main for bge-reranker-v2-m3: could not resolve the configured host'
        }
        return rerankerStatus()
      case 'embedding_model':
        return embeddingStatus()
      case 'download_embedding_model':
        if (!embeddingModel.present && embeddingModel.startedAt === null) embeddingModel.startedAt = Date.now()
        return embeddingStatus()
      case 'cancel_model_download':
        embeddingModel.startedAt = null
        return null
      case 'install_reranker':
        reranker.present = true
        reranker.error = null
        return rerankerStatus()
      case 'set_rerank_top_n':
        return undefined
      case 'ingest_all': {
        // Watch the status line: the same three lines core would send, on the same channel.
        setTimeout(() => bus.emit('ingest://event', { working: { phase: 'embedding', done: 0, total: 12, memberIndex: null, memberCount: null } }), 300)
        setTimeout(() => bus.emit('ingest://event', { working: { phase: 'embedding', done: 7, total: 12, memberIndex: null, memberCount: null } }), 900)
        setTimeout(() => bus.emit('ingest://event', { indexed: scanReport() }), 1400)
        setTimeout(() => bus.emit('ingest://event', { embedded: embedReport() }), 1800)
        for (const f of vault.files) if (f.kind === 'Note') f.state = 'Indexed'
        return undefined
      }
      case 'set_consent': {
        embeddingModel.enabled = Boolean(args.granted)
        const outcome: ConsentOutcome = {
          granted: Boolean(args.granted),
          npRefused: null,
          changed: ['models.auto_fetch'],
          provider: 'local-model',
          model: 'mxbai-embed-large',
          persistedTo: '/home/example/.config/note-processor/config.toml',
          fetchBytes: 309_855_456,
          autoFetch: 'written',
          autoFetchError: null,
        }
        return outcome
      }
      case 'embeddings_offer': {
        if (scenario !== 'consent') return null
        const offer: ConsentOffer = { modelId: 'mxbai-embed-large', bytes: 309_855_456, dataDir: '/home/example/.local/share/note-processor' }
        return offer
      }
      case 'embeddings_help': {
        const help: ConsentHelp = {
          gap: scenario === 'consent' ? 'providerMissing' : 'ready',
          provider: scenario === 'consent' ? null : 'local-model',
          modelId: 'mxbai-embed-large',
          linesToAdd: ['[embeddings]', 'provider = "local-model"', 'model = "mxbai-embed-large"'],
          configPath: '/home/example/.config/note-processor/config.toml',
          autoFetch: scenario === 'consent' ? false : true,
        }
        return help
      }
      case 'embeddings_status':
        return modelStatus()
      case 'diagnostics':
        return diagnostics()
      case 'flush_on_close':
        return undefined
      case 'history_status':
      case 'history_check_git':
      case 'history_set_git_path':
      case 'history_set_identity':
      case 'history_set_options':
        return historyStatus()
      case 'history_enable':
        fakeHistory.enabled = true
        fakeVersion('Jott: saved the folder as it was')
        return historyStatus()
      case 'history_disable':
        fakeHistory.enabled = false
        return historyStatus()
      case 'history_version_now':
        fakeVersion('Jott: saved a version')
        return historyStatus()
      case 'history_versions':
        return fakeHistory.versions.filter((v) => v.rel === rel).map(({ id, at, message, rel }): Version => ({ id, at, message, rel }))
      case 'history_version_text':
        return fakeHistory.versions.find((v) => v.id === String(args.id))?.text ?? ''
      case 'history_restore': {
        const version = fakeHistory.versions.find((v) => v.id === String(args.id))
        const file = vault.find(rel)
        if (version && file) vault.touch(file, version.text)
        fakeVersion(`Jott: restored ${rel}`)
        return { hash: 'h0', mtimeMs: Date.now() } satisfies WriteResult
      }
      case 'history_connect':
        fakeHistory.remote = String(args.url ?? '')
        return historyStatus()
      case 'history_disconnect':
        fakeHistory.remote = null
        return historyStatus()
      case 'history_sync':
        return { ...historyStatus(), lastSync: { atMs: Date.now(), outcome: { kind: 'upToDate' }, error: null } } satisfies HistoryStatus
      case 'chat_status':
        return fakeChat.status
      case 'chat_save_settings': {
        const settings = args.settings as ChatStatus['settings']
        fakeChat.status = { ...fakeChat.status, settings, ready: Boolean(settings.baseUrl && settings.model) }
        return fakeChat.status
      }
      case 'chat_set_token':
        fakeChat.status = { ...fakeChat.status, chatTokenSaved: Boolean(args.token) }
        return fakeChat.status
      case 'chat_test':
        return ['gemma3-12b', 'qwen3-8b']
      case 'chat_allow':
        fakeChat.allowed = true
        return null
      case 'chat_send':
        if (!fakeChat.allowed) {
          throw {
            kind: 'consentNeeded',
            message: 'Allow note text from this folder to go to the chat server first.',
            hosts: [{ host: 'localhost:1234', place: 'thisComputer', role: 'chat' }],
          }
        }
        return chatAnswer(String(args.question ?? ''))
      case 'chat_stop':
        fakeChat.stop?.()
        return true
      case 'chat_warm':
        return null
      case 'chat_reset':
        return null
      case 'chat_approve':
        return true
      case 'tokens_status':
        return fakeChat.tokens
      case 'tokens_set_shared':
        fakeChat.tokens = { ...fakeChat.tokens, shared: Boolean(args.on) }
        return fakeChat.tokens
      case 'tokens_set_shared_token':
        fakeChat.tokens = { ...fakeChat.tokens, sharedSaved: Boolean(args.token) }
        return fakeChat.tokens
      case 'okf_convert': {
        const title = displayTitle(String(args.rel ?? 'note.md'))
        const body = String(args.text ?? '').replace(/^---\n[\s\S]*?\n---\n/, '')
        const at = new Date().toISOString().replace(/\.\d+Z$/, 'Z')
        // Like a small model would: the first line goes missing, so the review has something to mark.
        const kept = body.trim().split('\n').slice(1).join('\n')
        const stem = String(args.rel ?? 'note.md')
          .split('/')
          .pop()!
          .replace(/\.md$/i, '')
          .toLowerCase()
          .replace(/[^a-z0-9]+/g, '-')
          .replace(/^-|-$/g, '') || 'note'
        const targetBundle = String(args.bundle ?? '').trim() || (fakeBundles()[0]?.rel ?? 'knowledge')
        const suggestedPath = `notes/${stem}.md`
        return {
          text: `---\ntype: Note\ntitle: "${title}"\ndescription: ${title}, converted in the harness.\ntags: [harness]\ngenerated: { by: "jott/${fakeChat.status.settings.model}", at: "${at}" }\n---\n\n${kept}\n`,
          model: fakeChat.status.settings.model,
          cut: false,
          check: { errors: [], warnings: [] },
          suggestedBundle: targetBundle,
          suggestedPath,
          mergesExisting: Boolean(vault.find(`${targetBundle}/${suggestedPath}`)),
        }
      }
      case 'okf_verify': {
        const at = new Date().toISOString().replace(/\.\d+Z$/, 'Z')
        return fakeVerify(String(args.text), String(args.reviewer), at)
      }
      case 'okf_cancel':
        return false
      case 'render_markdown':
        return fakeRender(String(args.text ?? ''))
      case 'okf_fields':
        return fakeOkfFields(String(args.text ?? ''))
      case 'okf_set_fields':
        return fakeSetFields(String(args.text ?? ''), args.edits as FieldEdit[])
      case 'okf_make_concept':
        return fakeMakeConcept(
          String(args.text ?? ''),
          args.edits as FieldEdit[],
          (args.author as string | null) ?? null,
          new Date().toISOString().replace(/\.\d+Z$/, 'Z'),
          Boolean(args.verified),
        )
      case 'okf_stamp_generated':
        return fakeStampGenerated(String(args.text ?? ''), String(args.author ?? ''), new Date().toISOString().replace(/\.\d+Z$/, 'Z'))
      case 'okf_accept': {
        const reviewer = (args.reviewer as string | null) ?? null
        const text = String(args.text ?? '')
        if (!reviewer) return text
        const at = new Date().toISOString().replace(/\.\d+Z$/, 'Z')
        return text.replace(/\n---\n/, `\nverified: { by: "human:${reviewer.trim()}", at: "${at}" }\n---\n`)
      }
      case 'okf_convert_wikilinks': {
        let converted = 0
        const text = String(args.text ?? '').replace(/\[\[([^\]|#]+)(?:\|([^\]]+))?\]\]/g, (_m, target: string, label?: string) => {
          converted++
          return `[${label ?? target}](${encodeURI(target.trim())}.md)`
        })
        return { text, converted, ambiguous: [] }
      }
      case 'okf_suggest_fields': {
        const title = displayTitle(String(args.rel ?? 'note.md'))
        return { type: 'Note', title, description: `${title}, suggested in the harness.`, tags: ['harness'] }
      }
      case 'okf_bundles':
        return fakeBundles()
      case 'okf_bundle_init': {
        const b = args.bundle as { folder: string; title: string; description: string; license: string | null }
        const folder = b.folder.trim().replace(/^\/+|\/+$/g, '')
        if (!folder) throw 'A bundle needs its own folder, not the vault root.'
        if (vault.find(`${folder}/index.md`)) throw `${folder}/index.md already exists.`
        if (!vault.find(folder)) putFolder(folder)
        const license = b.license ? `license: ${b.license}\n` : ''
        putNote(`${folder}/index.md`, `---\nokf_version: "0.3"\ntitle: "${b.title}"\ndescription: "${b.description}"\n${license}---\n\n# ${b.title}\n\n${b.description}\n`)
        putNote(`${folder}/log.md`, `# Log\n\n## ${localDay(new Date())}\n\n- Created the bundle.\n`)
        return fakeBundles().find((x) => x.rel === folder)
      }
      case 'okf_bundle_check': {
        const rel = String(args.bundle ?? '')
        const concepts = vault.files.filter((f) => f.kind === 'Note' && f.rel.startsWith(`${rel}/`) && !/\/(index|log)\.md$/.test(f.rel)).length
        const findings = vault.files
          .filter((f) => f.kind === 'Note' && f.rel.startsWith(`${rel}/`) && !/\/(index|log)\.md$/.test(f.rel) && !/^---\n[\s\S]*?\btype:/.test(f.text))
          .map((f) => ({ path: f.rel, line: 1, level: 'warning', code: 'W120', message: 'No type in the frontmatter, so this is not a concept.' }))
        return { bundle: rel, okfVersion: '0.3', concepts, filesChecked: concepts + 2, errors: 0, warnings: findings.length, info: 0, findings }
      }
      case 'okf_bundle_refresh':
        return [`${String(args.bundle ?? '')}/index.md`]
      case 'okf_import_read': {
        const paths = (args.paths as string[]) ?? []
        const urls = (args.urls as string[]) ?? []
        return [...paths, ...urls].map((input) => {
          const name = input.split(/[\\/]/).pop() || input
          const stem = name.replace(/\.[^.]+$/, '')
          const kind = /^https?:/.test(input) ? 'html' : (name.split('.').pop() ?? 'txt').toLowerCase()
          return {
            input,
            source: {
              sourceId: stem.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'source',
              kind,
              origin: input,
              fileName: name,
              title: stem,
              author: null,
              modified: null,
              markdown: `# ${stem}\n\nThe travel budget is 1200 EUR per trip.\n`,
              sha256: '0'.repeat(64),
              warnings: kind === 'pdf' ? ['Text only: images and scanned pages were not read.'] : [],
            },
            error: null,
          }
        })
      }
      case 'okf_import_propose': {
        const request = args.request as { bundle: string; sources: { sourceId: string; title: string | null; fileName: string }[] }
        const at = new Date().toISOString().replace(/\.\d+Z$/, 'Z')
        const model = fakeChat.status.settings.model
        const concepts = request.sources.map((s) => {
          const path = `notes/${s.sourceId}.md`
          const title = s.title ?? s.fileName
          return {
            path,
            title,
            sourceIds: [s.sourceId],
            text: `---\ntype: "Note"\ntitle: "${title}"\ndescription: "What ${title} says, imported in the harness."\nsources:\n  - id: "${s.sourceId}"\n    title: "${title}"\n    resource: "/references/originals/${s.fileName}"\ngenerated: { by: "jott/${model}", at: "${at}" }\n---\n\nThe travel budget is 1200 EUR per trip.[^${s.sourceId}]\n\n[^${s.sourceId}]: ${title}\n`,
            check: { errors: [], warnings: [] },
            grounding: [],
            exists: Boolean(vault.find(`${request.bundle}/${path}`)),
          }
        })
        return { model, concepts, problems: [], warnings: [] }
      }
      case 'okf_import_write': {
        const accepted = args.accepted as { bundle: string; concepts: { path: string; text: string }[] }
        const written: string[] = []
        for (const c of accepted.concepts) {
          const target = `${accepted.bundle}/${c.path.replace(/^\/+/, '')}`
          if (vault.find(target)) throw `${target} already exists.`
          const folder = target.split('/').slice(0, -1).join('/')
          if (folder && !vault.find(folder)) putFolder(folder)
          putNote(target, c.text)
          written.push(target)
        }
        return { concepts: written, originals: [], indexes: [`${accepted.bundle}/index.md`] }
      }
      case 'okf_bundle_concepts': {
        const bundleRel = String(args.bundle ?? '').replace(/^\/+|\/+$/g, '')
        return vault.files
          .filter(
            (f) =>
              f.kind === 'Note' &&
              f.rel.startsWith(`${bundleRel}/`) &&
              !f.rel.startsWith(`${bundleRel}/references/`) &&
              !/\/(index|log)\.md$/i.test(f.rel),
          )
          .flatMap((f) => {
            const parsed = fakeOkfFields(f.text)
            if (!parsed.concept) return []
            return [
              {
                path: f.rel.slice(bundleRel.length + 1),
                type: parsed.type ?? 'Note',
                title: parsed.title ?? displayTitle(f.rel),
                description: parsed.description ?? '',
              },
            ]
          })
      }
      case 'okf_file_into_bundle': {
        const req = args.request as {
          sourceRel: string
          original: string
          bundle: string
          conceptPath: string
          text: string
          reviewer?: string | null
          allowOverwrite?: boolean
          archiveOriginal?: boolean
        }
        const bundleRel = req.bundle.trim().replace(/^\/+|\/+$/g, '') || 'knowledge'
        if (!vault.find(`${bundleRel}/index.md`)) {
          if (!vault.find(bundleRel)) putFolder(bundleRel)
          putNote(`${bundleRel}/index.md`, `---\nokf_version: "0.3"\ntitle: "Knowledge"\ndescription: "Knowledge base."\n---\n\n# Knowledge\n`)
          putNote(`${bundleRel}/log.md`, `# Bundle history\n`)
        }
        const sub = req.conceptPath.replace(/^\/+/, '').endsWith('.md') ? req.conceptPath.replace(/^\/+/, '') : `${req.conceptPath.replace(/^\/+/, '')}.md`
        const target = `${bundleRel}/${sub}`
        const existingTarget = vault.find(target)
        const merged = Boolean(existingTarget && target !== req.sourceRel)
        if (merged && !req.allowOverwrite) throw `${target} already exists in the bundle.`
        const ensureFolders = (fullRel: string) => {
          const parts = fullRel.split('/').slice(0, -1)
          for (let i = 1; i <= parts.length; i++) {
            const dir = parts.slice(0, i).join('/')
            if (dir && !vault.find(dir)) putFolder(dir)
          }
        }
        let finalText = req.text
        if (req.reviewer?.trim()) {
          const at = new Date().toISOString().replace(/\.\d+Z$/, 'Z')
          finalText = finalText.replace(/\n---\n/, `\nverified: { by: "human:${req.reviewer.trim()}", at: "${at}" }\n---\n`)
        }
        let archivedTo: string | null = null
        if (req.archiveOriginal !== false && req.sourceRel !== target) {
          const slug = req.sourceRel.replace(/\.md$/i, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'note'
          archivedTo = `${bundleRel}/references/originals/${slug}.md.txt`
          ensureFolders(archivedTo)
          const srcTitle = displayTitle(req.sourceRel)
          finalText = finalText.replace(
            /\ngenerated:/,
            `\nsources:\n  - id: "${slug}"\n    title: "${srcTitle}"\n    resource: "/references/originals/${slug}.md.txt"\ngenerated:`,
          )
          vault.files = vault.files.filter((f) => f.rel !== req.sourceRel)
          vault.files.push({
            rel: archivedTo,
            kind: 'Attachment',
            size: req.original.length,
            mtimeMs: Date.now(),
            state: null,
            text: req.original,
            diskText: req.original,
            diskMtime: Date.now(),
          })
        }
        ensureFolders(target)
        putNote(target, finalText)
        return {
          conceptRel: target,
          bundle: bundleRel,
          archivedTo,
          merged,
          relinked: [],
          ambiguousLinks: [],
          indexes: [`${bundleRel}/index.md`],
        }
      }
      case 'okf_loose_notes': {
        const bundles = fakeBundles().map((b) => b.rel).filter(Boolean)
        const today = localDay(new Date())
        return vault.files
          .filter((f) => f.kind === 'Note' && f.rel.endsWith('.md') && !bundles.some((b) => f.rel.startsWith(`${b}/`)))
          .map((f) => {
            const parsed = fakeOkfFields(f.text)
            return {
              rel: f.rel,
              title: parsed.title ?? displayTitle(f.rel),
              words: f.text.split(/\s+/).filter(Boolean).length,
              isConcept: parsed.concept,
              isTodayDaily: f.rel === `daily/${today}.md` || f.rel.startsWith(`daily/${today}-`),
            }
          })
      }
      case 'okf_cluster_propose': {
        const request = args.request as { bundle: string; rels: string[] }
        const bundleRel = request.bundle.trim().replace(/^\/+|\/+$/g, '') || 'knowledge'
        const at = new Date().toISOString().replace(/\.\d+Z$/, 'Z')
        const model = fakeChat.status.settings.model
        const concepts = request.rels.map((r) => {
          const slug = r.replace(/\.md$/i, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'note'
          const title = displayTitle(r)
          const path = `notes/${slug}.md`
          return {
            path,
            title,
            sourceRels: [r],
            text: `---\ntype: "Note"\ntitle: "${title}"\ndescription: "${title}, clustered in the harness."\ntags: ["harness"]\nsources:\n  - id: "${slug}"\n    title: "${title}"\n    resource: "/references/originals/${slug}.md.txt"\ngenerated: { by: "jott/${model}", at: "${at}" }\n---\n\n# ${title}\n\nClustered from ${r}.[^${slug}]\n\n[^${slug}]: ${title}\n`,
            check: { errors: [], warnings: [] },
            grounding: [],
            mergesExisting: Boolean(vault.find(`${bundleRel}/${path}`)),
          }
        })
        return { bundle: bundleRel, model, concepts, problems: [], warnings: [] }
      }
      case 'okf_cluster_write': {
        const accepted = args.accepted as {
          bundle: string
          concepts: { path: string; text: string; sourceRels: string[]; allowOverwrite: boolean }[]
          archiveOriginals: boolean
        }
        const bundleRel = accepted.bundle.trim().replace(/^\/+|\/+$/g, '') || 'knowledge'
        if (!vault.find(`${bundleRel}/index.md`)) {
          if (!vault.find(bundleRel)) putFolder(bundleRel)
          putNote(`${bundleRel}/index.md`, `---\nokf_version: "0.3"\ntitle: "Knowledge"\ndescription: "Knowledge base."\n---\n\n# Knowledge\n`)
          putNote(`${bundleRel}/log.md`, `# Bundle history\n`)
        }
        const written: string[] = []
        const archived: string[] = []
        for (const c of accepted.concepts) {
          const target = `${bundleRel}/${c.path.replace(/^\/+/, '')}`
          const parts = target.split('/').slice(0, -1)
          for (let i = 1; i <= parts.length; i++) {
            const dir = parts.slice(0, i).join('/')
            if (dir && !vault.find(dir)) putFolder(dir)
          }
          putNote(target, c.text)
          written.push(target)
          if (accepted.archiveOriginals) {
            for (const src of c.sourceRels) {
              const origFile = vault.find(src)
              if (origFile && src !== target) {
                const slug = src.replace(/\.md$/i, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'note'
                const archRel = `${bundleRel}/references/originals/${slug}.md.txt`
                for (const dir of [`${bundleRel}/references`, `${bundleRel}/references/originals`]) {
                  if (!vault.find(dir)) putFolder(dir)
                }
                vault.files = vault.files.filter((f) => f.rel !== src)
                vault.files.push({
                  rel: archRel,
                  kind: 'Attachment',
                  size: origFile.text.length,
                  mtimeMs: Date.now(),
                  state: null,
                  text: origFile.text,
                  diskText: origFile.text,
                  diskMtime: Date.now(),
                })
                archived.push(archRel)
              }
            }
          }
        }
        return { bundle: bundleRel, concepts: written, archived, relinked: [], ambiguousLinks: [], indexes: [`${bundleRel}/index.md`] }
      }
      case 'embed_server_status':
        return fakeServer.view
      case 'embed_server_save': {
        const settings = args.settings as EmbedServerView['settings']
        fakeServer.view = { ...fakeServer.view, settings, ready: Boolean(settings.baseUrl && settings.model && settings.dim) }
        const host = settings.baseUrl.replace(/^https?:\/\//, '').split('/')[0] || null
        fakeServer.view = { ...fakeServer.view, host, place: host ? 'network' : null }
        return fakeServer.view
      }
      case 'embed_server_set_token':
        fakeServer.view = { ...fakeServer.view, tokenSaved: Boolean(args.token) }
        return fakeServer.view
      case 'embed_server_test':
        return 1024
      case 'embed_server_use':
        fakeServer.view = { ...fakeServer.view, inUse: Boolean(args.on) }
        return fakeServer.view
      case 'embed_server_allow':
        fakeServer.view = { ...fakeServer.view, allowedHere: true }
        return fakeServer.view
      case 'list_links': {
        const targetRel = args.rel ? String(args.rel) : null
        const incoming: { src: string; line: number; kind: string; target: string; snippet: string }[] = []
        const outgoing: { dst: string | null; line: number; kind: string; target: string }[] = []
        const unresolved: { src: string; line: number; kind: string; target: string; snippet: string }[] = []
        const notes = vault.files.filter((f) => f.kind === 'Note')
        for (const f of notes) {
          const lines = f.text.split('\n')
          lines.forEach((lineText, idx) => {
            for (const m of lineText.matchAll(/\[\[([^\]|#]+)(?:[|#][^\]]*)?\]\]/g)) {
              const t = m[1].trim()
              const found = notes.find((n) => n.rel === t || n.rel === `${t}.md` || n.rel.endsWith(`/${t}.md`))
              if (found) {
                if (found.rel === targetRel && f.rel !== targetRel) {
                  incoming.push({ src: f.rel, line: idx + 1, kind: 'wiki', target: t, snippet: lineText.trim() })
                }
                if (f.rel === targetRel) {
                  outgoing.push({ dst: found.rel, line: idx + 1, kind: 'wiki', target: t })
                }
              } else {
                if (f.rel === targetRel) outgoing.push({ dst: null, line: idx + 1, kind: 'wiki', target: t })
                unresolved.push({ src: f.rel, line: idx + 1, kind: 'wiki', target: t, snippet: lineText.trim() })
              }
            }
          })
        }
        return { indexed: true, incoming, outgoing, unresolved }
      }
      case 'preview_relink':
        return { from: String(args.from ?? ''), to: String(args.to ?? ''), edits: [] }
      case 'apply_relink':
        return []
      case 'save_image_asset': {
        const rawName = String(args.name ?? 'image.png').replace(/[^a-zA-Z0-9._-]/g, '-')
        const stem = rawName.replace(/\.[^.]+$/, '') || 'image'
        const savedRel = `assets/${stem}.png`
        if (!vault.find('assets')) putFolder('assets')
        if (!vault.find(savedRel)) {
          vault.files.push({
            rel: savedRel,
            kind: 'Image',
            size: String(args.base64 ?? '').length,
            mtimeMs: Date.now(),
            state: null,
            text: String(args.base64 ?? ''),
            diskText: '',
            diskMtime: Date.now(),
          })
        }
        return { rel: savedRel, alt: stem.replace(/[-_]/g, ' '), deduplicated: false }
      }
      case 'read_vault_image': {
        const img = vault.find(rel)
        // Minimal 1x1 transparent PNG fallback for fixture images in the browser harness.
        const fallbackPng = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
        const b64 = img && img.text ? img.text : fallbackPng
        return { rel, mime: 'image/png', base64: b64, size: b64.length }
      }
      case 'vault_index_extras': {
        const images = vault.files
          .filter((f) => f.kind === 'Image')
          .map((f) => ({
            rel: f.rel,
            name: f.rel.split('/').pop() ?? f.rel,
            size: f.size,
            mtimeMs: f.mtimeMs,
            altTexts: [],
            linkedNotes: [],
          }))
        const tagMap = new Map<string, Set<string>>()
        for (const f of vault.files.filter((n) => n.kind === 'Note')) {
          for (const m of f.text.matchAll(/(?:^|\s)#([a-zA-Z][a-zA-Z0-9_-]*)/g)) {
            const tag = m[1].toLowerCase()
            if (!tagMap.has(tag)) tagMap.set(tag, new Set())
            tagMap.get(tag)!.add(f.rel)
          }
        }
        const tags = [...tagMap.entries()].map(([tag, set]) => ({ tag, count: set.size, notes: [...set] }))
        return { images, tags }
      }
      case 'resolve_entry_path':
        return rel ? `${vault.path}/${rel}` : vault.path
      default:
        throw { kind: 'npRefused', message: `the harness has no command named ${cmd}` }
    }
  })()
  return later(answer as T, scenario === 'indexing' ? 220 : 30)
}

/** So a screenshot can say what it is a picture of, and so `Tree.svelte`'s rows are typed rather than inferred. */
export const harness = { scenario, started, rowFor: (rel: string): NodeEntry | undefined => vault.files.find((f) => f.rel === rel) }

function putNote(rel: string, text: string) {
  const now = Date.now()
  vault.files.push({ rel, kind: 'Note', size: text.length, mtimeMs: now, state: 'Waiting', text, diskText: text, diskMtime: now })
}

function putFolder(rel: string) {
  const parts = rel.split('/')
  for (let i = 1; i <= parts.length; i++) {
    const folder = parts.slice(0, i).join('/')
    if (!vault.find(folder)) vault.files.push({ rel: folder, kind: 'Folder', size: 0, mtimeMs: Date.now(), state: null, text: '', diskText: '', diskMtime: Date.now() })
  }
}

/** Folders whose index.md says `okf_version`, read the way core reads them. */
function fakeBundles() {
  const field = (text: string, key: string) => text.match(new RegExp(`^${key}:\\s*"?([^"\\n]*)"?\\s*$`, 'm'))?.[1] ?? null
  return vault.files
    .filter((f) => f.kind === 'Note' && /(^|\/)index\.md$/.test(f.rel) && /^okf_version:/m.test(f.text))
    .map((f) => ({
      rel: f.rel.replace(/\/?index\.md$/, ''),
      okfVersion: field(f.text, 'okf_version'),
      title: field(f.text, 'title'),
      description: field(f.text, 'description'),
      license: field(f.text, 'license'),
    }))
    .sort((a, b) => a.rel.localeCompare(b.rel))
}
