<script lang="ts">
  // The note itself: CodeMirror 6 with markdown tinting, line wrap on, no minimap (§9), and every
  // save-or-not decision taken by `saveState()` rather than by anything in this file (§11, §14).

  import { onDestroy, tick, untrack } from 'svelte'
  import { Decoration, EditorView, MatchDecorator, ViewPlugin, keymap, lineNumbers, type DecorationSet, type ViewUpdate } from '@codemirror/view'
  import { Compartment, EditorState, RangeSet, StateField, Transaction, type Extension } from '@codemirror/state'
  import { defaultKeymap, history, historyKeymap, indentWithTab, redo, undo } from '@codemirror/commands'
  import { listIndentLines } from './listIndent'
  import { checkboxIn, toggledLine } from './taskToggle'
  import { autocompletion, type CompletionContext, type CompletionResult } from '@codemirror/autocomplete'
  import { linkContext, linkInsert, linkTargets } from './linkComplete'
  import { markdown, pasteURLAsLink } from '@codemirror/lang-markdown'
  import { bracketMatching, syntaxHighlighting, defaultHighlightStyle } from '@codemirror/language'
  import { markdownStyle, sourceStyle } from './markdownStyle'
  import { applyMark, togglePair, type MarkKind } from './markdownEdit'
  import { applyBlock, setHeading, type BlockKind, type Changes } from './markdownInsert'
  import { activeMarks } from './markdownState'
  import { livePreview } from './livePreview'
  import { frontmatter } from './frontmatter'
  import { showsEditor, showsPreview, clampSplit, type ViewMode } from './editorMode'
  import { lineForTop, topForLine, type Anchor } from './scrollSync'
  import { linkGoal, wikilinkGoal, type LinkGoal } from './noteLinks'
  import { displayName } from './palette'
  import Toolbar from './Toolbar.svelte'
  import Preview from './Preview.svelte'
  import OkfPanel from './OkfPanel.svelte'
  import FindBar from './FindBar.svelte'
  import BacklinksPanel from './BacklinksPanel.svelte'
  import { currentScheme, watchScheme, type Scheme } from './darkMode'
  import { matchRanges } from './highlight'
  import { saveState, wantsSave, type SavePhase } from './saveState'
  import { hashText } from './hashText'
  import {
    chatStatus,
    okfConvertWikilinks,
    okfFields,
    okfMakeConcept,
    okfSetFields,
    okfStampGenerated,
    okfSuggestFields,
    okfVerify,
    renderMarkdown,
    saveImageAsset,
  } from './ipc'
  import { countWikilinks, resolveSourceGoal, suggestSentence } from './okf'
  import {
    extractImageFiles,
    fileToBase64,
    formatImageMarkdown,
    isRasterImageName,
    JOTT_TREE_DRAG_MIME,
    relativeVaultLink,
  } from './vaultImages'
  import { extractHeadings, findInText, type OutlineHeading } from './navHistory'
  import type { FieldEdit, NodeEntry, NoteContent, NoteLinksView, OkfFields, WriteResult } from './ipc'

  /** Half a second of typing is the most a crash may take (§18.13), so the mirror does not wait for the save tick. */
  const MIRROR_AFTER_MS = 500
  /** §9's autosave: two seconds after the last keystroke, plus blur and unload. */
  const AUTOSAVE_AFTER_MS = 2_000

  /** The bar, in the order it draws — and the order `markdownState.ts` reports marks back in. Seven controls is a
   * deliberate limit: anything wider stops being a toolbar and starts being a menu that needs its own reason. */
  const KINDS = ['bold', 'italic', 'code', 'link', 'bullet', 'task', 'heading'] as const satisfies readonly MarkKind[]
  const LABELS: Record<MarkKind, string> = {
    bold: 'B',
    italic: 'I',
    code: 'Code',
    link: 'Link',
    bullet: '•',
    task: '☐',
    heading: 'H',
  }
  const TITLES: Record<MarkKind, string> = {
    bold: 'Bold (Ctrl+B)',
    italic: 'Italic (Ctrl+I)',
    code: 'Inline code (Ctrl+E)',
    link: 'Link (Ctrl+K)',
    bullet: 'Bulleted list',
    task: 'Task — a checkbox on the line',
    heading: 'Heading — steps ## then ### then off',
  }

  let {
    rel,
    note,
    external,
    saveSignal = 0,
    kept = false,
    highlight = '',
    highlightPrefix = false,
    readonly = false,
    onphase,
    onsave,
    onmirror,
    onusemirror,
    ondiscardmirror,
    onreload,
    onkeep,
    openFolder,
    notes = [],
    caretToEnd = null,
    mode = 'styled',
    toolbar = false,
    lineNumbersOn = true,
    split = 0.5,
    onsplit,
    makingOkf = false,
    onmakingdone,
    reviewer = '',
    onreviewer,
    onopenlink,
    onerror,
    findOpen = $bindable(false),
    links = null,
    onopenbacklink,
    onimageadded,
    onheadings,
  }: {
    rel: string | null
    /** What the file said when this buffer was filled — and what a reload replaces the buffer with. */
    note: NoteContent | null
    /** Bumped by the parent to put text in from outside: a reload, or an accepted mirror (§14, §18.13). */
    external: { text: string; token: number } | null
    /** Bumped by the parent when someone presses Ctrl+S with focus outside the editor. The editor itself binds
     *  Mod-s while it has focus; a window-level binding cannot reach into the buffer from out there, and copying
     *  the text up "so the app can save it" would put a second copy of somebody's words in memory. So the parent
     *  asks, and this saves what is actually on screen. */
    saveSignal?: number
    /** "Keep typing" was pressed for this note: the banner has been answered, so it stands down. */
    kept?: boolean
    /** The words that made this note show up in a search, marked in the text and scrolled to. Empty means
     * nobody searched, or this note was opened from the tree rather than from a hit. */
    highlight?: string
    /** Whether the search that produced these marks widened words (note-processor#6). The marks in a result row and
     *  the marks in the note it opens are answered by the same module with the same flag, or they disagree about what
     *  matched — which is the §18.11 complaint in a new place. */
    highlightPrefix?: boolean
    /** Show it, do not offer to change it: note-processor's own catalogue (§9). Core also refuses the write, so this
     *  is not the only thing standing between someone and a damaged index — it is the thing that stops the window
     *  from looking like an editor when it isn't one. */
    readonly?: boolean
    /** The parent needs the phase to decide what an outside change means (§14): a clean buffer reloads,
     * a dirty one asks. It is reported, never recomputed there. */
    onphase?: (phase: SavePhase) => void
    onsave: (rel: string, text: string) => Promise<WriteResult>
    onmirror: (rel: string, text: string) => void
    onusemirror: () => void
    ondiscardmirror: () => void
    onreload: () => void
    onkeep: () => void
    /** Offered only when nothing is open, and it is the parent's own open-folder action — the pane does not get to
     *  invent a second way into a vault, and a button that did nothing in a window with no folder would be worse
     *  than the sentence it replaces. */
    openFolder?: () => void
    /** The folder's listing, for completing a link to another note. Read when the list opens, so a note created a
     *  moment ago is already offered. */
    notes?: NodeEntry[]
    /** Put the caret at the end of `rel` and focus it, once per `token`: Ctrl+Shift+T lands at the end of today's
     *  note, which is the end of its Notes section, ready to type. */
    caretToEnd?: { rel: string; token: number } | null
    /** How the note is shown (`editorMode.ts`). The buffer exists in every mode, hidden in `reading`, so saving, undo
     *  and the conflict check never depend on what is drawn. */
    mode?: ViewMode
    /** The formatting toolbar above the note. */
    toolbar?: boolean
    /** Line numbers where the raw markdown is shown (Source, and the left half of Split). */
    lineNumbersOn?: boolean
    /** The editor's share of the split view. */
    split?: number
    onsplit?: (share: number) => void
    /** "Make OKF concept" was chosen for this note: the OKF panel shows its form. */
    makingOkf?: boolean
    /** The form was used or dismissed. */
    onmakingdone?: () => void
    /** The person's name in OKF, without `human:`; empty until they give one. */
    reviewer?: string
    onreviewer?: (name: string) => void
    /** A link in the rendered note leads to another note or outside. */
    onopenlink?: (goal: Exclude<LinkGoal, { kind: 'none' } | { kind: 'anchor' }>) => void
    /** Something the person asked for could not be done; one sentence to show them. */
    onerror?: (message: string) => void
    /** In-note Ctrl+F search bar visibility. */
    findOpen?: boolean
    /** Backlinks and outgoing link status for this note. */
    links?: NoteLinksView | null
    onopenbacklink?: (rel: string, highlight?: string) => void
    /** Called when an external image was saved into `assets/` so the sidebar tree refreshes. */
    onimageadded?: (rel: string) => void
    /** Live headings outline of the open note. */
    onheadings?: (headings: OutlineHeading[]) => void
  } = $props()

  let caretDone = 0

  /** Honour `caretToEnd` if it is for the note in this view and has not been used yet. */
  function placeRequestedCaret() {
    const ask = untrack(() => caretToEnd)
    if (!view || !ask || ask.token === caretDone || ask.rel !== untrack(() => rel)) return
    caretDone = ask.token
    const end = view.state.doc.length
    view.dispatch({ selection: { anchor: end }, effects: EditorView.scrollIntoView(end, { y: 'end' }) })
    view.focus()
  }

  // The request can arrive for a note that is already open (no reopen follows), or just before one opens.
  $effect(() => {
    void caretToEnd
    placeRequestedCaret()
  })

  /** `[[` or `](` opens a list of the folder's notes; choosing one writes a standard markdown link (`linkComplete.ts`). */
  function completeLink(context: CompletionContext): CompletionResult | null {
    const line = context.state.doc.lineAt(context.pos)
    const typed = linkContext(line.text.slice(0, context.pos - line.from))
    if (!typed) return null
    const here = untrack(() => rel)
    const targets = linkTargets(untrack(() => notes), here, typed.query)
    // A name shared by two notes shows its folder; a unique one does not need it.
    const seen = new Map<string, number>()
    for (const target of targets) seen.set(target.name, (seen.get(target.name) ?? 0) + 1)
    return {
      from: line.from + typed.from,
      // The query is matched here, by `linkTargets`; CodeMirror must not filter the list a second time on the label.
      filter: false,
      options: targets.map((target) => ({
        label: target.name,
        detail: (seen.get(target.name) ?? 0) > 1 || typed.query === '' ? target.folder || undefined : undefined,
        type: 'text',
        apply: linkInsert(typed.kind, here, target),
      })),
    }
  }

  /** Search marks live in their own compartment: changing the query reconfigures the highlighting and nothing
   * else, so it cannot disturb the buffer, the caret or the undo history (§4's rule about Ctrl+S applies
   * equally to a keystroke in the search box). */
  const highlighter = new Compartment()
  const findHighlighter = new Compartment()
  const themer = new Compartment()
  /** Editable or display, per file. A compartment because switching notes must not rebuild the buffer: opening a
   *  read-only catalogue and then a note again should leave undo history where it belongs. */
  const editable = new Compartment()
  /** What the mode draws over the same buffer: highlighting, hidden markers, line numbers. Reconfigured on a mode
   *  change, so switching modes keeps the text, the caret and the undo history. */
  const presenter = new Compartment()

  function presentation(which: ViewMode, numbers: boolean): Extension {
    if (which === 'source' || which === 'split') {
      return [syntaxHighlighting(sourceStyle), numbers ? lineNumbers() : [], EditorView.editorAttributes.of({ class: 'jott-source' })]
    }
    if (which === 'live') return [syntaxHighlighting(markdownStyle), livePreview(() => untrack(() => rel))]
    return syntaxHighlighting(markdownStyle)
  }

  /** The window's colours, handed to CodeMirror as a theme of the right facet rather than left to a CSS race.
   *
   *  Asking CodeMirror for its dark facet is the part that matters. Untold, it paints its light defaults — caret
   *  `1.2px solid black`, bright blue selection, native caret `black` — while our stylesheet paints near-black
   *  paper, and a tester reads that as "the cursor is near invisible in dark mode". Through a theme the colours
   *  arrive inside CM's own style module, where they cannot be out-injected.
   *
   *  The palette stays in CSS (`--ink`, `--paper`): this hands over `var(…)`, so dark mode still means one set of
   *  numbers, in `app.css`, rather than a second copy that can drift. */
  function jottTheme(scheme: Scheme): Extension {
    const dark = scheme === 'dark'
    return [
      EditorView.darkTheme.of(dark),
      // CM's own dark/light markers are generated class names (`ͼ2_…`), which is fine for a stylesheet and useless
      // to a person opening devtools — or to a test. This says, in the DOM, which scheme the editor was told.
      EditorView.editorAttributes.of({ class: dark ? 'jott-dark' : 'jott-light' }),
      EditorView.theme(
        {
          '&': { backgroundColor: 'var(--paper)', color: 'var(--ink)' },
          // The caret this window has is the browser's own: `drawSelection()` — the one extension that creates
          // CodeMirror's `.cm-cursor` elements — is deliberately not installed, so a note editor can keep the platform
          // caret and its OS-level blink instead of paying a layout cycle per update. That makes this the only place the
          // caret's colour can be decided: an injected style module lands after the bundled stylesheet, so app.css
          // cannot outvote it. 0.0.16 wrote `transparent` here, under a comment saying CodeMirror hides the native caret
          // itself — it does not, that hiding ships inside `drawSelection()` — and the result was a note pane with no
          // caret at all, reported twice as "the cursor looks like no cursor".
          '.cm-content': { caretColor: 'var(--ink)' },
          '.cm-selectionBackground, .cm-content ::selection': {
            backgroundColor: dark ? '#3a4a5e' : '#cfe3f5',
          },
          '.cm-activeLine': { backgroundColor: dark ? '#242221' : '#f2f1ef' },
        },
        { dark },
      ),
    ]
  }

  /** Where the query's words are in this text, marked. Offsets come from `highlight.ts`, which is also what
   * the result list marks with — the row and the note it opens cannot disagree about what matched (§18.11). */
  function highlightExtension(query: string, prefix: boolean): Extension {
    if (!query) return []
    const mark = Decoration.mark({ class: 'cm-jott-match' })
    const build = (state: EditorState) =>
      RangeSet.of(
        matchRanges(state.doc.toString(), query, prefix).map((range) => mark.range(range.from, range.to)),
        true,
      )
    return StateField.define<ReturnType<typeof build>>({
      create: build,
      update: (value, transaction) => (transaction.docChanged ? build(transaction.state) : value),
      provide: (field) => EditorView.decorations.from(field),
    })
  }

  let host: HTMLDivElement | undefined = $state()
  let view: EditorView | undefined
  /** The text this buffer last matched the file with, and its hash — the reference every question below
   * is asked against (`dirty`, `diskChanged`, `saved`). */
  let baseline = ''
  let baselineHash = ''
  let currentHash = $state('')
  let savedHash: string | undefined = $state()
  let saving = $state(false)
  /** Which marks hold the caret, so a button is lit rather than guessed. Recomputed on every text *and* selection
   *  change — a bar that only notices typing goes stale on the first arrow key, and a stale button is worse than no
   *  button because it claims to be information. */
  let marks = $state<MarkKind[]>([])
  /** The selection bubble: where it sits over the text, and whether there is a selection to format. It hides when the
   *  editor loses focus and comes back with the next selection. */
  let bubble = $state<{ top: number; left: number } | null>(null)
  let section: HTMLElement | undefined = $state()

  function placeBubble(state: EditorState) {
    const range = state.selection.main
    if (range.empty || untrack(() => readonly) || !view) {
      bubble = null
      return
    }
    let top = 8
    let left = 0
    try {
      const at = view.coordsAtPos(range.from)
      const box = section?.getBoundingClientRect()
      if (at && box) {
        top = Math.max(4, at.top - box.top - 44)
        left = Math.max(8, at.left - box.left - 20)
      }
    } catch {
      // No layout to measure (a test window): the bubble sits at the top of the pane.
    }
    bubble = { top, left }
  }

  /** Apply one mark to the current selection. Returns whether it did anything, so a key binding can tell CodeMirror
   *  to stop looking for another handler. */
  function runMark(kind: MarkKind): boolean {
    const viewNow = view
    // A read-only file has no bar on screen and must not be reachable by the keyboard either: core refuses the write,
    // so a shortcut that edited np's catalogue would leave somebody typing in a buffer that can never be saved.
    if (!viewNow || readonly) return false
    const sel = viewNow.state.selection.main
    const edit = applyMark(viewNow.state.doc.toString(), { from: sel.from, to: sel.to }, kind)
    if (edit === null) return false
    // One transaction carrying both the change and the selection. Two transactions would be two undo steps, and the
    // first Ctrl+Z would put the text back while leaving the caret where the markers had been.
    viewNow.dispatch({
      changes: { from: edit.from, to: edit.to, insert: edit.insert },
      selection: { anchor: edit.anchor, head: edit.head },
      scrollIntoView: true,
      // A name of its own, because CodeMirror composes two adjacent edits into one undo event when `userEvent` is
      // unset or looks like typing (`joinableUserEvent`) and they land inside `newGroupDelay` — 500 ms. Two quick
      // presses would otherwise be one step, and the first Ctrl+Z would appear to do nothing at all.
      userEvent: 'format',
    })
    viewNow.focus()
    return true
  }

  /** The caret line's heading level, for the toolbar's paragraph/heading menu. */
  let headingNow = $state(0)

  /** A change list from `markdownInsert.ts`, as one undo step. */
  function runChanges(result: Changes | null): boolean {
    const viewNow = view
    if (!viewNow || readonly || result === null) return false
    viewNow.dispatch({
      changes: result.changes,
      selection: { anchor: result.anchor, head: result.head },
      scrollIntoView: true,
      userEvent: 'format',
    })
    viewNow.focus()
    return true
  }

  function selectionNow() {
    const sel = view!.state.selection.main
    return { from: sel.from, to: sel.to }
  }

  function runBlock(kind: BlockKind) {
    if (view) runChanges(applyBlock(view.state.doc.toString(), selectionNow(), kind))
  }

  function runHeading(level: number) {
    if (view) runChanges(setHeading(view.state.doc.toString(), selectionNow(), level))
  }

  function runStrike() {
    if (!view || readonly) return
    const edit = togglePair(view.state.doc.toString(), selectionNow(), '~~', '~~')
    runChanges({ changes: [{ from: edit.from, to: edit.to, insert: edit.insert }], anchor: edit.anchor, head: edit.head })
  }

  function runHistory(step: 'undo' | 'redo') {
    if (!view || readonly) return
    if (step === 'undo') undo(view)
    else redo(view)
    view.focus()
  }

  /** Put new text in the buffer as one change covering only what differs, so the caret, the scroll position and the
   *  undo step stay where a person expects — the OKF panel's edits are a line or two at the top of a long note. */
  function applyText(next: string, userEvent = 'input.okf') {
    const viewNow = view
    if (!viewNow) return
    const current = viewNow.state.doc.toString()
    if (current === next) return
    let start = 0
    while (start < current.length && start < next.length && current.charCodeAt(start) === next.charCodeAt(start)) start++
    let endCurrent = current.length
    let endNext = next.length
    while (endCurrent > start && endNext > start && current.charCodeAt(endCurrent - 1) === next.charCodeAt(endNext - 1)) {
      endCurrent--
      endNext--
    }
    viewNow.dispatch({ changes: { from: start, to: endCurrent, insert: next.slice(start, endNext) }, userEvent })
  }

  // ---- what is derived from the text: the rendered note and the OKF fields ----

  /** Core's sanitised HTML for the reading and split views (`render.rs`). */
  let previewHtml = $state('')
  let okf = $state<OkfFields | null>(null)
  /** How many `[[wikilinks]]` the note has outside code; the OKF panel offers to write them as standard links. */
  let wikilinkCount = $state(0)
  /** The concept was changed and saved, and nobody has answered the offer to record who changed it. */
  let offerStamp = $state(false)
  /** The person edited the text since the last change that already says who made it (make, review, stamp). */
  let changedSinceStamp = false
  /** "Not now": no more offers for this note while it stays open. */
  let stampDismissed = false
  let derivedTimer: ReturnType<typeof setTimeout> | undefined
  let derivedGen = 0

  function failure(error: unknown): string {
    if (error && typeof error === 'object' && 'message' in error) return String((error as { message: unknown }).message)
    return String(error)
  }

  function scheduleDerived(delay = 200) {
    clearTimeout(derivedTimer)
    derivedTimer = setTimeout(() => void refreshDerived(), delay)
  }

  async function refreshDerived() {
    const viewNow = view
    if (!viewNow) return
    const text = viewNow.state.doc.toString()
    const gen = ++derivedGen
    const wantPreview = showsPreview(untrack(() => mode))
    const isReadonly = untrack(() => readonly)
    try {
      const [fields, rendered] = await Promise.all([
        isReadonly ? Promise.resolve(null) : okfFields(text),
        wantPreview ? renderMarkdown(text) : Promise.resolve(null),
      ])
      if (gen !== derivedGen) return
      okf = fields
      wikilinkCount = countWikilinks(text)
      if (rendered) {
        previewHtml = rendered.html
        await tick()
        syncPreviewFromEditor()
      }
      onheadings?.(extractHeadings(text))
    } catch {
      // A core without these commands: the note still edits and saves; there is just no preview or panel to show.
      onheadings?.(extractHeadings(text))
    }
  }

  async function okfEdit(edits: FieldEdit[]) {
    if (!view) return
    try {
      applyText(await okfSetFields(view.state.doc.toString(), edits))
    } catch (error) {
      onerror?.(failure(error))
    }
  }

  /** Every file in the folder, for resolving `[[wikilinks]]`. */
  const linkFiles = () => notes.filter((n) => n.kind !== 'Folder').map((n) => n.rel)

  async function okfMake(edits: FieldEdit[], links: boolean, verified: boolean, author?: string) {
    if (!view) return
    const who = (author ?? reviewer).trim()
    try {
      applyText(await okfMakeConcept(view.state.doc.toString(), edits, who || null, links ? rel : null, links ? linkFiles() : [], verified))
      changedSinceStamp = false
      onmakingdone?.()
      void refreshDerived()
    } catch (error) {
      onerror?.(failure(error))
    }
  }

  async function okfLinks() {
    if (!view || rel === null) return
    try {
      const result = await okfConvertWikilinks(view.state.doc.toString(), rel, linkFiles())
      if (result.converted > 0) applyText(result.text)
      const left = result.ambiguous.map((a) => `${a.link} could be ${a.files.join(' or ')}`)
      onerror?.(
        `Converted ${result.converted} wikilink${result.converted === 1 ? '' : 's'}.` +
          (left.length ? ` Left as they were: ${left.join('; ')}.` : ''),
      )
    } catch (error) {
      onerror?.(failure(error))
    }
  }

  async function okfSuggestPrepare(): Promise<string> {
    if (rel === null) throw new Error('No note is open.')
    const status = await chatStatus()
    if (!status.ready) throw new Error('Suggesting needs a chat model. Set one up in Settings → Endpoints first.')
    const name = rel.slice(rel.lastIndexOf('/') + 1).replace(/\.md$/i, '')
    return suggestSentence(name, status.settings.model, status.host, status.place)
  }

  const okfSuggest = () => okfSuggestFields(rel ?? '', view?.state.doc.toString() ?? '')

  async function okfReview(who?: string) {
    if (!view) return
    const name = (who ?? reviewer).trim()
    if (!name) {
      onerror?.('Give your name in OKF first: Edit fields → Your name in OKF.')
      return
    }
    try {
      applyText(await okfVerify(view.state.doc.toString(), name))
      changedSinceStamp = false
      offerStamp = false
      void refreshDerived()
    } catch (error) {
      onerror?.(failure(error))
    }
  }

  async function okfStamp(who?: string) {
    const name = (who ?? reviewer).trim()
    if (!view || !name) return
    try {
      applyText(await okfStampGenerated(view.state.doc.toString(), name))
      changedSinceStamp = false
      offerStamp = false
      void refreshDerived()
    } catch (error) {
      onerror?.(failure(error))
    }
  }

  /** The note's own title for the make form: its first `# ` heading, or its file name. */
  function titleGuess(): string {
    const text = view?.state.doc.toString() ?? ''
    const h1 = /^#[ \t]+(.+)$/m.exec(text)
    return h1 ? h1[1].trim() : rel ? displayName(rel) : ''
  }

  // ---- the rendered note: links, task boxes, and keeping the split view's halves together ----

  let previewScroller = $state<HTMLElement | undefined>()
  let panes: HTMLElement | undefined = $state()
  /** The split share while the divider is dragged; the parent remembers it when the drag ends. */
  let splitNow = $state(0.5)
  $effect(() => {
    splitNow = clampSplit(split)
  })

  function followLink(link: { href: string | null; wikilink: string | null }) {
    const here = rel ?? ''
    if (link.wikilink) {
      const target = wikilinkGoal(link.wikilink, notes, here)
      if (target) onopenlink?.({ kind: 'note', rel: target })
      else onerror?.(`No single note named “${link.wikilink}” in this folder.`)
      return
    }
    const goal = link.href ? linkGoal(link.href, here) : ({ kind: 'none' } as const)
    if (goal.kind === 'note' || goal.kind === 'external') onopenlink?.(goal)
  }

  function toggleTaskLine(n: number) {
    const viewNow = view
    if (!viewNow || readonly || n < 1 || n > viewNow.state.doc.lines) return
    const line = viewNow.state.doc.line(n)
    const next = toggledLine(line.text)
    if (next !== null) viewNow.dispatch({ changes: { from: line.from, to: line.to, insert: next }, userEvent: 'input.toggle' })
  }

  function jumpTo(n: number) {
    const viewNow = view
    if (!viewNow || n < 1 || n > viewNow.state.doc.lines) return
    const at = viewNow.state.doc.line(n).from
    if (showsEditor(mode)) {
      viewNow.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: 'center' }) })
      viewNow.focus()
    }
    if (showsPreview(mode) && previewScroller) {
      previewScroller.scrollTop = topForLine(anchors(), n)
    }
  }

  export function jumpToLine(n: number) {
    jumpTo(n)
  }

  // ---- In-note Find (Ctrl+F) ----

  let findBarRef = $state<FindBar | null>(null)
  let findQuery = $state('')
  let findIndex = $state(0)
  let findMatches = $state<{ from: number; to: number; line: number }[]>([])

  export function openFind() {
    if (view && showsEditor(mode)) {
      const sel = view.state.selection.main
      if (!sel.empty) {
        const selectedText = view.state.doc.sliceString(sel.from, sel.to)
        if (!selectedText.includes('\n') && selectedText.length <= 80) {
          findQuery = selectedText
        }
      }
    }
    findOpen = true
    void findBarRef?.focusAndSelect()
  }

  function closeFind() {
    findOpen = false
    if (view && showsEditor(mode)) view.focus()
  }

  function findExtension(matches: { from: number; to: number }[], activeIdx: number): Extension {
    if (!findOpen || matches.length === 0) return []
    const passive = Decoration.mark({ class: 'cm-jott-find' })
    const active = Decoration.mark({ class: 'cm-jott-find-active' })
    return StateField.define<DecorationSet>({
      create: () =>
        RangeSet.of(
          matches.map((m, i) => (i === activeIdx ? active : passive).range(m.from, m.to)),
          true,
        ),
      update: (val) => val,
      provide: (f) => EditorView.decorations.from(f),
    })
  }

  function refreshFindMatches(scrollToMatch: boolean) {
    const viewNow = view
    if (!viewNow || !findOpen || !findQuery) {
      findMatches = []
      findIndex = 0
      viewNow?.dispatch({ effects: findHighlighter.reconfigure([]) })
      return
    }
    const matches = findInText(viewNow.state.doc.toString(), findQuery)
    findMatches = matches
    if (matches.length === 0) {
      findIndex = 0
      viewNow.dispatch({ effects: findHighlighter.reconfigure([]) })
      return
    }
    const clamped = ((findIndex % matches.length) + matches.length) % matches.length
    findIndex = clamped
    viewNow.dispatch({
      effects: [
        findHighlighter.reconfigure(findExtension(matches, clamped)),
        ...(scrollToMatch && showsEditor(mode) ? [EditorView.scrollIntoView(matches[clamped].from, { y: 'center' })] : []),
      ],
    })
    if (scrollToMatch && showsPreview(mode) && previewScroller) {
      previewScroller.scrollTop = topForLine(anchors(), matches[clamped].line)
    }
  }

  function stepFind(delta: 1 | -1) {
    if (findMatches.length === 0) return
    findIndex = ((findIndex + delta) % findMatches.length + findMatches.length) % findMatches.length
    refreshFindMatches(true)
  }

  $effect(() => {
    void findOpen
    void findQuery
    untrack(() => refreshFindMatches(true))
  })

  // ---- Drag-and-drop & clipboard image import into `assets/` ----

  let draggingFiles = $state(false)

  function insertSnippetAt(pos: number | null, snippet: string) {
    const viewNow = view
    if (!viewNow || readonly) return
    const doc = viewNow.state.doc
    const at = pos !== null ? Math.max(0, Math.min(doc.length, pos)) : viewNow.state.selection.main.head
    const beforeChar = at > 0 ? doc.sliceString(at - 1, at) : ''
    const afterChar = at < doc.length ? doc.sliceString(at, at + 1) : ''
    const prefix = beforeChar && !/\s/.test(beforeChar) ? '\n' : ''
    const suffix = afterChar && !/\s/.test(afterChar) ? '\n' : ''
    const insert = `${prefix}${snippet}${suffix}`
    viewNow.dispatch({
      changes: { from: at, to: at, insert },
      selection: { anchor: at + insert.length },
      scrollIntoView: true,
      userEvent: 'input.paste',
    })
    viewNow.focus()
  }

  export function insertVaultImage(imageRel: string) {
    if (!view || readonly) return
    const stem = imageRel.slice(imageRel.lastIndexOf('/') + 1).replace(/\.[^.]+$/, '').replace(/[-_]/g, ' ')
    const relLink = relativeVaultLink(rel, imageRel)
    insertSnippetAt(null, formatImageMarkdown(stem || 'image', relLink))
  }

  async function importImageFiles(files: File[], dropPos: number | null) {
    if (readonly || !rel || files.length === 0) return
    const snippets: string[] = []
    for (const file of files) {
      try {
        const b64 = await fileToBase64(file)
        const saved = await saveImageAsset(file.name || 'image.png', b64)
        onimageadded?.(saved.rel)
        const relLink = relativeVaultLink(rel, saved.rel)
        snippets.push(formatImageMarkdown(saved.alt, relLink))
      } catch (error) {
        onerror?.(failure(error))
      }
    }
    if (snippets.length > 0) {
      insertSnippetAt(dropPos, snippets.join('\n\n'))
    }
  }

  function handleTreeItemDrop(draggedRel: string, dropPos: number | null): boolean {
    if (readonly || !rel || !draggedRel) return false
    const relLink = relativeVaultLink(rel, draggedRel)
    if (isRasterImageName(draggedRel)) {
      const stem = draggedRel.slice(draggedRel.lastIndexOf('/') + 1).replace(/\.[^.]+$/, '').replace(/[-_]/g, ' ')
      insertSnippetAt(dropPos, formatImageMarkdown(stem || 'image', relLink))
      return true
    }
    const label = displayName(draggedRel)
    insertSnippetAt(dropPos, `[${label}](${relLink})`)
    return true
  }

  function onSectionDragOver(event: DragEvent) {
    if (readonly || !rel) return
    const types = event.dataTransfer?.types ?? []
    if (types.includes('Files') || types.includes(JOTT_TREE_DRAG_MIME)) {
      event.preventDefault()
      if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy'
      draggingFiles = true
    }
  }

  function onSectionDragLeave(event: DragEvent) {
    if (!section || (event.relatedTarget instanceof Node && section.contains(event.relatedTarget))) return
    draggingFiles = false
  }

  function safeDropPos(event: DragEvent, v: EditorView | undefined): number | null {
    if (!v || typeof event.clientX !== 'number' || typeof event.clientY !== 'number' || !Number.isFinite(event.clientX) || !Number.isFinite(event.clientY)) {
      return null
    }
    try {
      return v.posAtCoords({ x: event.clientX, y: event.clientY })
    } catch {
      return null
    }
  }

  function onSectionDrop(event: DragEvent) {
    draggingFiles = false
    if (readonly || !rel || !event.dataTransfer) return
    const pos = showsEditor(mode) ? safeDropPos(event, view) : null
    const treeRel = event.dataTransfer.getData(JOTT_TREE_DRAG_MIME)
    if (treeRel) {
      event.preventDefault()
      event.stopPropagation()
      handleTreeItemDrop(treeRel, pos)
      return
    }
    const images = extractImageFiles(event.dataTransfer)
    if (images.length > 0) {
      event.preventDefault()
      event.stopPropagation()
      void importImageFiles(images, pos)
    }
  }

  /** Which side moved last, so the other side's answering scroll is not taken as a new move. */
  let syncing: 'editor' | 'preview' | null = null
  let syncTimer: ReturnType<typeof setTimeout> | undefined

  function hold(side: 'editor' | 'preview') {
    syncing = side
    clearTimeout(syncTimer)
    syncTimer = setTimeout(() => (syncing = null), 120)
  }

  function anchors(): Anchor[] {
    if (!previewScroller) return []
    return [...previewScroller.querySelectorAll<HTMLElement>('.blk[data-line]')]
      .map((el) => ({ line: Number(el.dataset.line), top: el.offsetTop }))
      .filter((a) => Number.isFinite(a.line))
  }

  function syncPreviewFromEditor() {
    const viewNow = view
    const box = previewScroller
    if (!viewNow || !box || untrack(() => mode) !== 'split' || syncing === 'preview') return
    const top = viewNow.scrollDOM.scrollTop
    const block = viewNow.lineBlockAtHeight(top)
    const fraction = block.height > 0 ? Math.min(1, Math.max(0, (top - block.top) / block.height)) : 0
    hold('editor')
    box.scrollTop = topForLine(anchors(), viewNow.state.doc.lineAt(block.from).number + fraction)
  }

  function syncEditorFromPreview() {
    const viewNow = view
    const box = previewScroller
    if (!viewNow || !box || untrack(() => mode) !== 'split' || syncing === 'editor') return
    const line = lineForTop(anchors(), box.scrollTop)
    const n = Math.max(1, Math.min(viewNow.state.doc.lines, Math.floor(line)))
    const block = viewNow.lineBlockAt(viewNow.state.doc.line(n).from)
    hold('preview')
    viewNow.scrollDOM.scrollTop = block.top + (line - n) * block.height
  }

  $effect(() => {
    const box = previewScroller
    if (!box) return
    box.addEventListener('scroll', syncEditorFromPreview, { passive: true })
    return () => box.removeEventListener('scroll', syncEditorFromPreview)
  })

  function dragDivider(event: PointerEvent) {
    if (!panes) return
    event.preventDefault()
    const target = event.currentTarget as HTMLElement
    target.setPointerCapture(event.pointerId)
    const box = panes.getBoundingClientRect()
    const move = (e: PointerEvent) => {
      if (box.width > 0) splitNow = clampSplit((e.clientX - box.left) / box.width)
    }
    const up = () => {
      target.removeEventListener('pointermove', move)
      target.removeEventListener('pointerup', up)
      onsplit?.(splitNow)
      view?.requestMeasure()
    }
    target.addEventListener('pointermove', move)
    target.addEventListener('pointerup', up)
  }

  function nudgeDivider(event: KeyboardEvent) {
    const step = event.key === 'ArrowLeft' ? -0.05 : event.key === 'ArrowRight' ? 0.05 : 0
    if (step === 0) return
    event.preventDefault()
    splitNow = clampSplit(splitNow + step)
    onsplit?.(splitNow)
  }

  // A note that already is a concept opens the panel's edit form instead; the panel ends the request itself.

  // A mode change redraws the same buffer: new presentation, and the preview when one is now on screen.
  $effect(() => {
    const which = mode
    const numbers = lineNumbersOn
    const viewNow = view
    if (!viewNow) return
    untrack(() => {
      viewNow.dispatch({ effects: presenter.reconfigure(presentation(which, numbers)) })
      if (showsPreview(which)) void refreshDerived()
      // Coming back from `reading`, the editor was `display: none` and measured nothing.
      viewNow.requestMeasure()
    })
  })

  const phase: SavePhase = $derived(
    saveState({
      dirty: currentHash !== baselineHash,
      // Compared against the bytes we read or wrote, never against "some time ago" (§14).
      diskChanged: note !== null && note.diskHash !== baselineHash,
      saving,
      savedHash,
      currentHash,
    }),
  )

  $effect(() => onphase?.(phase))

  // The desktop's scheme, tracked rather than sampled once: Windows follows the clock, and a window that painted
  // light ink on dark paper after 19:00 would be the same bug wearing a different hour.
  $effect(() => {
    const stop = watchScheme((next) => (scheme = next))
    return () => stop()
  })

  /** A scheme change reconfigures the theme only. The buffer, the caret's history and anything unsaved stay where
   *  they are — rebuilding the editor to change a colour would be the cure that kills the patient (§18.13). */
  $effect(() => {
    const wanted = scheme
    const viewNow = view
    if (!viewNow) return
    untrack(() => viewNow.dispatch({ effects: themer.reconfigure(jottTheme(wanted)) }))
  })

  let mirrorTimer: ReturnType<typeof setTimeout> | undefined
  let saveTimer: ReturnType<typeof setTimeout> | undefined

  /** What scheme the desktop asked for, followed while this window is open. */
  let scheme = $state<Scheme>(currentScheme())

  /** One undo step for the whole move. `false` hands the key on: not a list item, a read-only file, or more than one
   *  caret, where "the item" stops meaning one thing. */
  function indentList(v: EditorView, direction: 1 | -1): boolean {
    if (v.state.readOnly || !v.state.facet(EditorView.editable) || v.state.selection.ranges.length > 1) return false
    const { from, to } = v.state.selection.main
    const doc = v.state.doc
    const first = doc.lineAt(from).number
    // A selection that ends at the very start of a line has not chosen that line.
    const endLine = doc.lineAt(to)
    const last = to > from && endLine.from === to ? endLine.number - 1 : endLine.number
    // `doc.toJSON()` is the lines without their breaks, whatever the file used (CodeMirror splits CRLF too).
    const lines = doc.toJSON()
    // The move and any renumbering it causes arrive as whole-line replacements, applied as one transaction.
    const replaced = listIndentLines(lines, first, Math.max(first, last), direction)
    if (replaced === null) return false
    if (replaced.size > 0) {
      v.dispatch({
        changes: [...replaced].map(([n, text]) => {
          const line = doc.line(n)
          return { from: line.from, to: line.to, insert: text }
        }),
        userEvent: direction === 1 ? 'input.indent' : 'delete.dedent',
      })
    }
    return true
  }

  function canEdit(v: EditorView): boolean {
    return !v.state.readOnly && v.state.facet(EditorView.editable)
  }

  /** Ctrl+Enter: tick or untick every task the selection touches, as one undo step. `false` on lines with no task,
   *  so the key keeps CodeMirror's own meaning there. */
  function toggleTasks(v: EditorView): boolean {
    if (!canEdit(v)) return false
    const doc = v.state.doc
    const seen = new Set<number>()
    const changes: { from: number; to: number; insert: string }[] = []
    for (const range of v.state.selection.ranges) {
      for (let n = doc.lineAt(range.from).number; n <= doc.lineAt(range.to).number; n++) {
        if (seen.has(n)) continue
        seen.add(n)
        const line = doc.line(n)
        const next = toggledLine(line.text)
        if (next !== null) changes.push({ from: line.from, to: line.to, insert: next })
      }
    }
    if (changes.length === 0) return false
    v.dispatch({ changes, userEvent: 'input.toggle' })
    return true
  }

  /** Ctrl+Click / Cmd+Click on a `[label](href)` or `[[wikilink]]` inside CodeMirror opens the target. */
  function ctrlClickLink(event: MouseEvent, v: EditorView): boolean {
    if (event.button !== 0 || !(event.ctrlKey || event.metaKey)) return false
    const pos = v.posAtCoords({ x: event.clientX, y: event.clientY }, false)
    const line = v.state.doc.lineAt(pos)
    const col = pos - line.from
    for (const m of line.text.matchAll(/\[\[([^\]|\n]+)(?:\|[^\]\n]+)?\]\]/g)) {
      const start = m.index ?? 0
      const end = start + m[0].length
      if (col >= start && col <= end) {
        event.preventDefault()
        followLink({ href: null, wikilink: m[1].trim() })
        return true
      }
    }
    for (const m of line.text.matchAll(/!?\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g)) {
      const start = m.index ?? 0
      const end = start + m[0].length
      if (col >= start && col <= end) {
        event.preventDefault()
        followLink({ href: m[1].trim(), wikilink: null })
        return true
      }
    }
    return false
  }

  /** A click on a task's `[ ]` ticks it; Ctrl+Click follows a link; anything else is an ordinary click. */
  function clickBox(event: MouseEvent, v: EditorView): boolean {
    if (ctrlClickLink(event, v)) return true
    if (event.button !== 0 || event.shiftKey || event.ctrlKey || event.metaKey || event.altKey || !canEdit(v)) return false
    const pos = v.posAtCoords({ x: event.clientX, y: event.clientY }, false)
    const line = v.state.doc.lineAt(pos)
    const box = checkboxIn(line.text)
    if (!box || pos < line.from + box.from || pos > line.from + box.to) return false
    event.preventDefault()
    v.dispatch({
      changes: { from: line.from, to: line.to, insert: toggledLine(line.text)! },
      userEvent: 'input.toggle',
    })
    return true
  }

  /** The boxes get a pointer, so a click on one looks like what it does. */
  const boxMarks = new MatchDecorator({
    regexp: /(?<=^[ \t]*(?:[-*+]|\d{1,9}[.)]) +)\[[ xX]\]/g,
    decoration: Decoration.mark({ class: 'cm-jott-box' }),
  })
  const boxPlugin = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet
      constructor(v: EditorView) {
        this.decorations = boxMarks.createDeco(v)
      }
      update(update: ViewUpdate) {
        this.decorations = boxMarks.updateDeco(update, this.decorations)
      }
    },
    { decorations: (plugin) => plugin.decorations },
  )

  function extensions() {
    return [
      themer.of(jottTheme(untrack(() => scheme))),
      // Note the negation, which is easy to get backwards: `readonly` describes the file, the facet describes
      // whether typing is accepted. Reading it straight hands out an editor for exactly the file nobody may edit.
      editable.of(EditorView.editable.of(!untrack(() => readonly))),
      history(),
      bracketMatching(),
      markdown({ extensions: [frontmatter] }),
      // The default style stays a fallback — it covers the tags our own style says nothing about.
      syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
      presenter.of(presentation(untrack(() => mode), untrack(() => lineNumbersOn))),
      EditorView.lineWrapping,
      // Only the link source: no word completion, which would pop a list over every sentence.
      autocompletion({ override: [completeLink], activateOnTyping: true, icons: false }),
      // A URL pasted over selected text becomes `[text](url)`; pasted anywhere else it is just the URL.
      pasteURLAsLink,
      boxPlugin,
      keymap.of([
        // Mod-s is CodeMirror's "jump to line" by default. Here it means save, and nothing else (§9).
        { key: 'Mod-s', mac: 'Mod-s', preventDefault: true, run: () => (void saveNow(), true) },
        // The four formatting keys, ahead of the defaults because a keymap answers in order and these are ours.
        // `run` returning false — a read-only file, or a mark with nothing to do — lets the keystroke fall through
        // instead of swallowing it.
        { key: 'Mod-b', mac: 'Mod-b', run: () => runMark('bold') },
        { key: 'Mod-i', mac: 'Mod-i', run: () => runMark('italic') },
        { key: 'Mod-e', mac: 'Mod-e', run: () => runMark('code') },
        { key: 'Mod-k', mac: 'Mod-k', run: () => runMark('link') },
        // Ahead of the defaults, where Mod-Enter inserts a blank line; on a line with no task it still does.
        { key: 'Mod-Enter', run: toggleTasks },
        // Ctrl+L belongs to the window (the chat), so CodeMirror's select-line binding is left out.
        ...defaultKeymap.filter((binding) => binding.key !== 'Mod-l'),
        ...historyKeymap,
        // On a list item, Tab and Shift+Tab move the item with its sub-items (`listIndent.ts`); anywhere else they fall
        // through to CodeMirror's ordinary indent below.
        { key: 'Tab', run: (v) => indentList(v, 1), shift: (v) => indentList(v, -1) },
        indentWithTab,
        // No `markdownKeymap` here. `markdown()` above installs the language pack's own keys itself — `addKeymap`
        // defaults to true — and does it at `Prec.high`, so a copy of that list down here would sit below the one
        // that answers and read, to the next person, like the reason Enter continues a list.
      ]),
      EditorView.domEventHandlers({
        blur: () => {
          bubble = null
          void saveNow()
          return true
        },
        mousedown: clickBox,
        paste: (event, v) => {
          if (!canEdit(v)) return false
          const images = extractImageFiles(event.clipboardData)
          if (images.length === 0) return false
          event.preventDefault()
          void importImageFiles(images, v.state.selection.main.head)
          return true
        },
        drop: (event, v) => {
          draggingFiles = false
          if (!canEdit(v) || !event.dataTransfer) return false
          const pos = safeDropPos(event, v)
          const treeRel = event.dataTransfer.getData(JOTT_TREE_DRAG_MIME)
          if (treeRel) {
            event.preventDefault()
            return handleTreeItemDrop(treeRel, pos)
          }
          const images = extractImageFiles(event.dataTransfer)
          if (images.length === 0) return false
          event.preventDefault()
          void importImageFiles(images, pos)
          return true
        },
      }),
      // Read untracked on purpose: this runs inside the effect that opens a note, and a keystroke in the
      // search box must not re-run that effect — it would rebuild the buffer under someone typing (§4).
      highlighter.of(highlightExtension(untrack(() => highlight), untrack(() => highlightPrefix))),
      findHighlighter.of([]),
    ]
  }

  /** The query changed while this note is open: swap the marks, and land the reader on the first one. Only
   * the highlighting is reconfigured — the text, the caret's history and any unsaved typing are untouched. */
  $effect(() => {
    const query = highlight
    // Tracked beside the query: flipping "match word beginnings" re-marks and re-scrolls this note, because the words
    // that matched genuinely changed and marks left over from the other mode would be a lie about the previous search.
    const prefix = highlightPrefix
    const viewNow = view
    if (!viewNow) return
    untrack(() => {
      viewNow.dispatch({ effects: highlighter.reconfigure(highlightExtension(query, prefix)) })
      if (!query) return
      const [first] = matchRanges(viewNow.state.doc.toString(), query, prefix)
      if (!first) return
      // Vector-only hits have no words to land on, and jumping to the top of a note nobody matched is worse
      // than not moving at all.
      viewNow.dispatch({ selection: { anchor: first.to }, effects: EditorView.scrollIntoView(first.from, { y: 'center' }) })
    })
  })

  function open(text: string) {
    view?.destroy()
    if (!host) return
    view = new EditorView({
      state: EditorState.create({ doc: text, extensions: [...extensions(), EditorView.updateListener.of(onUpdate)] }),
      parent: host,
    })
    marks = activeMarks(view.state)
    bubble = null
    view.scrollDOM.addEventListener('scroll', syncPreviewFromEditor, { passive: true })
    placeRequestedCaret()
    void refreshDerived()
  }

  // Which note these numbers describe. Hashing is async and a fast switch (or a save that finishes after
  // one) would otherwise let the previous note's digest land as the new note's baseline — after which the
  // window calls untouched text "unsaved" and offers to write it somewhere it was never typed (§4).
  let generation = 0

  function setBaseline(text: string, hash: string) {
    baseline = text
    baselineHash = hash
    currentHash = hash
    // "Saved" is a claim about bytes this app wrote (§11). Reading a file makes no such claim.
    savedHash = undefined
  }

  async function saveNow() {
    // Nothing to write, and nothing that should ever be written: np's catalogue is regenerated by np. Autosave,
    // blur and Ctrl+S all funnel through here, so the guard belongs once, in the one path they share.
    if (readonly) return
    if (!rel || !view || saving) return
    const which = rel
    const gen = generation
    const text = view.state.doc.toString()
    const hash = await hashText(text)
    // The note changed while the digest was being computed: this text belongs to a buffer that is gone.
    if (which !== rel || gen !== generation) return
    if (!wantsSave({ dirty: hash !== baselineHash, diskChanged: (note?.diskHash ?? '') !== baselineHash, saving, savedHash, currentHash: hash })) {
      return
    }
    saving = true
    try {
      const result = await onsave(which, text)
      if (which !== rel || gen !== generation) return
      // The answer carries the hash of the bytes that landed, so `saved` is a fact about the disk (§11).
      setBaseline(text, result.hash)
      savedHash = result.hash
      // A concept the person changed: offer, once, to record them as who changed it (never done on its own).
      if (okf?.concept && changedSinceStamp && !stampDismissed) offerStamp = true
    } finally {
      saving = false
    }
  }

  // A file that arrived read-only, or a note opened after a catalogue: the same view, one facet changed. The text
  // stays selectable and copyable — refusing to edit was never a reason to withhold what it says.
  $effect(() => {
    const writable = !readonly
    const viewNow = view
    if (!viewNow) return
    untrack(() => viewNow.dispatch({ effects: editable.reconfigure(EditorView.editable.of(writable)) }))
  })

  // Ctrl+S from the window. `> 0` so mounting an editor does not save a note nobody touched.
  $effect(() => {
    if (saveSignal > 0) void saveNow()
  })

  function schedule() {
    clearTimeout(mirrorTimer)
    clearTimeout(saveTimer)
    if (!rel) return
    mirrorTimer = setTimeout(() => {
      const text = view?.state.doc.toString()
      if (rel && text !== undefined && text !== baseline) onmirror(rel, text)
    }, MIRROR_AFTER_MS)
    saveTimer = setTimeout(() => void saveNow(), AUTOSAVE_AFTER_MS)
  }

  function onUpdate(update: ViewUpdate) {
    if (update.docChanged || update.selectionSet) {
      marks = activeMarks(update.state)
      placeBubble(update.state)
      const line = update.state.doc.lineAt(update.state.selection.main.head).text
      headingNow = /^(#{1,6})[ \t]/.exec(line)?.[1].length ?? 0
    }
    // Anything that is not a change to the text (a cursor move, a scroll) must not start a save timer.
    if (!update.docChanged || !view) return
    // The person's own edits — typing, formatting, ticking — not the OKF panel's or text arriving from outside.
    if (update.transactions.some((tr) => tr.docChanged && tr.annotation(Transaction.userEvent) !== undefined && !tr.isUserEvent('input.okf'))) {
      changedSinceStamp = true
    }
    if (findOpen) refreshFindMatches(false)
    scheduleDerived()
    const text = view.state.doc.toString()
    void hashText(text).then((hash) => (currentHash = hash))
    schedule()
  }

  // A different note: fill the editor with it. The same note whose file changed is not touched — that is
  // §14's conversation, held in the banner below.
  $effect(() => {
    const which = rel
    if (!which || !host) return
    // `rel` is the only thing tracked. The text is read once, untracked: App replaces `note` after every
    // save and on every outside change, and rebuilding an editor from that signal would throw away the
    // buffer, the caret and the undo history the moment someone pressed Ctrl+S (§4). Content arriving from
    // outside has its own effect below, driven by a token the parent bumps deliberately.
    const text = untrack(() => note?.text ?? '')
    const gen = ++generation
    void hashText(text).then((hash) => {
      if (gen === generation) setBaseline(text, hash)
    })
    okf = null
    previewHtml = ''
    offerStamp = false
    changedSinceStamp = false
    stampDismissed = false
    open(text)
    // The `rel` this buffer was opened as, captured rather than read later: the parent changes `rel` to switch notes,
    // and a teardown flush has to be about the file whose text is on screen.
    const openedRel = rel
    return () => {
      clearTimeout(mirrorTimer)
      clearTimeout(saveTimer)
      // A buffer being thrown away mid-tick must not lose typing (§18.13). The mirror tick is half a second after
      // the last keystroke, and this cleanup used to cancel it — so closing a note, pressing Escape, or switching
      // folder inside that window left unsaved text with nothing on record about it. Closing still writes nothing to
      // the note itself: `onmirror` is core's memory of an unsaved buffer, not a save.
      const leaving = view?.state.doc.toString()
      if (openedRel && leaving !== undefined && leaving !== baseline) onmirror(openedRel, leaving)
      view?.destroy()
      view = undefined
    }
  })

  // Text arriving from outside the editor: a reload after a conflict, or an accepted mirror.
  $effect(() => {
    const token = external?.token ?? 0
    if (!token || !view) return
    const text = external!.text
    const gen = ++generation
    void hashText(text).then((hash) => {
      if (gen === generation) setBaseline(text, hash)
    })
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } })
  })

  function onPageHide() {
    // Unload is a save point (§9). Whether the IPC call survives the webview going away is not something
    // this app gets to assume — which is why §18.13 mirrors the buffer as well.
    void saveNow()
  }
  window.addEventListener('pagehide', onPageHide)
  onDestroy(() => {
    window.removeEventListener('pagehide', onPageHide)
    clearTimeout(mirrorTimer)
    clearTimeout(saveTimer)
    clearTimeout(derivedTimer)
    clearTimeout(syncTimer)
    view?.destroy()
    view = undefined
  })

  /** The banner's character count is the only place this file counts anything; it is a hint, not a claim. */
  const mirroredLength = $derived(note?.mirrored ? note.mirrored.text.length : 0)
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
  class="editor"
  class:drop-active={draggingFiles && !readonly && rel !== null}
  bind:this={section}
  ondragover={onSectionDragOver}
  ondragleave={onSectionDragLeave}
  ondrop={onSectionDrop}
>
  {#if findOpen && rel !== null}
    <FindBar
      bind:this={findBarRef}
      bind:query={findQuery}
      currentIndex={findIndex}
      totalMatches={findMatches.length}
      onnext={() => stepFind(1)}
      onprev={() => stepFind(-1)}
      onclose={closeFind}
    />
  {/if}
  {#if draggingFiles && !readonly && rel !== null}
    <div class="drop-overlay" aria-hidden="true" data-testid="editor-drop-overlay">
      <span>Drop image to save in <code>assets/</code> and insert into note</span>
    </div>
  {/if}
  {#if readonly && rel}
    <p class="banner quiet" data-testid="read-only">
      This is note-processor’s own index. Read it if you like — Jott will not edit it, and np rewrites it on the next pass.
    </p>
  {/if}
  {#if !rel}
    <!-- The pane used to be a sentence floating in a void: correct, and not something you could act on. The button is
         the same handler as the toolbar's `Open…`, so there is one way in and it appears where the eye already is. -->
    <div class="placeholder" data-testid="no-note">
      <p class="lead">Nothing is open.</p>
      <p>Choose a note on the left, or make one — Jott reads plain markdown files wherever you keep them.</p>
      {#if openFolder}
        <button type="button" class="primary" onclick={openFolder}>Open a notes folder</button>
      {/if}
    </div>
  {:else}
    {#if phase === 'conflict' && !kept}
      <div class="banner" role="alert">
        <span>This file changed outside Jott while you had unsaved typing. Nothing has been overwritten.</span>
        <button type="button" onclick={onreload}>Reload the file</button>
        <button type="button" onclick={onkeep}>Keep typing</button>
      </div>
    {/if}

    {#if note?.mirrored}
      <div class="banner">
        <span>You had unsaved text from an earlier session ({mirroredLength} characters).</span>
        <button type="button" onclick={onusemirror}>Use it</button>
        <button type="button" onclick={ondiscardmirror}>Discard it</button>
      </div>
    {/if}

    {#if !readonly}
      <OkfPanel
        fields={okf}
        making={makingOkf}
        defaultTitle={makingOkf ? titleGuess() : ''}
        {reviewer}
        {offerStamp}
        wikilinks={wikilinkCount}
        onedit={(edits) => void okfEdit(edits)}
        onmake={(edits, links, verified, author) => void okfMake(edits, links, verified, author)}
        oncancelmake={() => onmakingdone?.()}
        onconvertlinks={() => void okfLinks()}
        onsource={(resource) => {
          const goal = resolveSourceGoal(resource, rel ?? '', linkFiles())
          if (goal.kind === 'note' || goal.kind === 'external') onopenlink?.(goal)
        }}
        onsuggestprepare={okfSuggestPrepare}
        onsuggest={okfSuggest}
        onreview={(who) => void okfReview(who)}
        onstamp={(who) => void okfStamp(who)}
        ondismissstamp={() => {
          offerStamp = false
          stampDismissed = true
        }}
        onreviewer={(name) => onreviewer?.(name)}
      />
    {/if}

    {#if toolbar && !readonly && showsEditor(mode)}
      <Toolbar
        {marks}
        heading={headingNow}
        onmark={(kind) => void runMark(kind)}
        onstrike={runStrike}
        onblock={runBlock}
        onheading={runHeading}
        onundo={() => runHistory('undo')}
        onredo={() => runHistory('redo')}
      />
    {/if}

    <div
      class="panes"
      data-mode={mode}
      data-testid="panes"
      bind:this={panes}
      style:grid-template-columns={mode === 'split' ? `${splitNow}fr 6px ${1 - splitNow}fr` : null}
    >
      <div class="cm" bind:this={host} hidden={!showsEditor(mode)}></div>
      {#if mode === 'split'}
        <!-- A focusable separator is ARIA's resizer (it carries a value), which Svelte's check does not know. -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
        <div
          class="divider"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize the split"
          aria-valuenow={Math.round(splitNow * 100)}
          aria-valuemin={20}
          aria-valuemax={80}
          tabindex="0"
          onpointerdown={dragDivider}
          onkeydown={nudgeDivider}
        ></div>
      {/if}
      {#if showsPreview(mode)}
        <Preview
          html={previewHtml}
          {rel}
          bind:scroller={previewScroller}
          onlink={followLink}
          ontask={toggleTaskLine}
          onjump={mode === 'split' ? jumpTo : undefined}
          {readonly}
        />
      {/if}
    </div>
    {#if links && rel !== null}
      <BacklinksPanel
        {links}
        onopen={(src, hl) => onopenbacklink?.(src, hl)}
        onjump={jumpTo}
      />
    {/if}
    {#if bubble && !readonly}
      <!-- Over the selection, only while there is one. `mousedown` is stopped so a press keeps the selection it acts on. -->
      <div
        class="format-bar"
        data-testid="format-bar"
        role="toolbar"
        aria-label="Formatting"
        tabindex="-1"
        style:top="{bubble.top}px"
        style:left="{bubble.left}px"
        onmousedown={(event) => event.preventDefault()}
      >
        {#each KINDS as kind (kind)}
          <button
            type="button"
            data-mark={kind}
            aria-pressed={marks.includes(kind)}
            title={TITLES[kind]}
            onclick={() => runMark(kind)}>{LABELS[kind]}</button>
        {/each}
      </div>
    {/if}
  {/if}
</section>

<style>
  .editor {
    position: relative;
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    height: 100%;
  }
  .placeholder {
    margin: auto;
    display: grid;
    gap: 0.35rem;
    justify-items: start;
    max-width: 27rem;
    color: var(--muted);
    font-size: 0.9rem;
    text-align: start;
  }
  .placeholder p {
    margin: 0;
  }
  .placeholder .lead {
    color: var(--ink);
    font-size: 1.05rem;
    font-weight: 600;
  }
  .placeholder button {
    margin-block-start: 0.45rem;
  }
  .format-bar {
    position: absolute;
    z-index: 5;
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: 8px;
    background: var(--ink);
    color: var(--paper);
    box-shadow: 0 6px 20px rgb(0 0 0 / 18%);
  }
  .format-bar button {
    min-width: 1.75rem;
    height: 1.6rem;
    padding: 0 0.45rem;
    font-size: 12.5px;
    line-height: 1;
    border: 0;
    border-radius: 5px;
    background: none;
    color: inherit;
  }
  .format-bar button:hover:not(:disabled) {
    background: color-mix(in srgb, var(--paper) 18%, transparent);
  }
  .format-bar button[aria-pressed='true'] {
    background: color-mix(in srgb, var(--paper) 26%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--paper) 40%, transparent);
  }
  .format-bar button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .format-bar button[data-mark='bold'] {
    font-weight: 700;
  }
  .format-bar button[data-mark='italic'] {
    font-style: italic;
  }
  .cm {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: hidden;
  }
  .cm[hidden] {
    display: none;
  }
  .panes {
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .panes[data-mode='split'] {
    display: grid;
  }
  .divider {
    cursor: col-resize;
    background: var(--line);
    touch-action: none;
  }
  .divider:hover,
  .divider:focus-visible {
    background: var(--accent-soft);
    outline: none;
  }
  /* The raw markdown: the file's own characters, in a face where they line up. Left-aligned and full width — this is
     the view for seeing exactly what is in the file, not for reading it. */
  .cm :global(.jott-source .cm-content) {
    font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
    font-size: 13.5px;
    line-height: 1.6;
    padding-inline: 1rem;
  }
  .cm :global(.jott-source .cm-gutters) {
    border-right: 1px solid var(--line);
    font-size: 12px;
  }
  .cm :global(.cm-jott-check) {
    margin: 0 0.2em 0 0;
    vertical-align: -0.1em;
    cursor: pointer;
    accent-color: var(--accent);
  }
  .cm :global(.cm-editor) {
    height: 100%;
    /* CodeMirror's default surface is white with black text, which is a bright rectangle in a dark window
       and fights the ink everything else mixes from `currentColor`. Take the palette; caret and selection
       follow `color` from there. */
    background: var(--paper);
    color: var(--ink);
  }

  /* Writing gets a prose face and a measure.
     Prose, because a note is read more than it is typed and CodeMirror's default monospace makes two pages of
     markdown look like a build log; the markers are still on screen (§20), so alignment was never guaranteed by the
     font anyway. Code keeps the mono face — a table or an indented block loses its shape in a proportional one.
     Measure, because a line that runs the full width of a wide window is hard to follow back to its start; `max()`
     keeps at least a thumb's width of padding on a narrow window and centres the column on a wide one. The padding
     is inside `.cm-content`, not a margin on it, so clicking anywhere in the row still puts the caret where you
     clicked. */
  .cm :global(.cm-content) {
    font-family: ui-sans-serif, system-ui, 'Segoe UI', Roboto, sans-serif;
    font-size: 15.5px;
    line-height: 1.7;
    padding-block: 1.5rem 40vh;
    padding-inline: max(1.5rem, calc((100% - 700px) / 2));
  }
  .cm :global(.md-code),
  .cm :global(.cm-comment) {
    font-family: ui-monospace, 'Cascadia Mono', 'DejaVu Sans Mono', monospace;
    font-size: 0.9em;
  }
  /* The caret. There is exactly one rule here because there is exactly one caret — the browser's — and it is already
     coloured by the theme above. What remains is the case a custom property cannot survive: Windows high-contrast mode
     replaces `--ink` with system colours, so the caret takes the system's text-on-canvas colour instead.

     Nothing blinks on purpose. CodeMirror blinks its drawn caret by animating a layer that this app never creates, and
     the native caret obeys the OS setting the user actually chose (including "no blinking"). */
  @media (forced-colors: active) {
    .cm :global(.cm-editor .cm-content) {
      caret-color: CanvasText;
    }
  }

  /* ---- markdown, styled. The classes come from `markdownStyle.ts`; a class named there and not here renders
        as plain text, which a test refuses. ------------------------------------------------------------- */
  /* `defaultHighlightStyle` — installed by this window for the tags our own rules do not reach — gives every heading
     `text-decoration: underline`, and nothing here cancelled it. Underline is the cue links wear in this editor,
     deliberately, so a note whose every title is underlined reads as a page of things to click. Size and weight say
     "heading" on their own; the cancellation goes on all six levels because these rules are what a reader looks for. */
  .cm :global(.cm-content .md-h1) {
    font-size: 1.75em;
    letter-spacing: -0.01em;
    font-weight: 700;
    line-height: 1.25;
    text-decoration: none;
  }
  .cm :global(.cm-content .md-h2) {
    font-size: 1.3em;
    font-weight: 700;
    line-height: 1.3;
    text-decoration: none;
  }
  .cm :global(.cm-content .md-h3) {
    font-size: 1.15em;
    font-weight: 600;
    text-decoration: none;
  }
  .cm :global(.cm-content .md-h4) {
    font-weight: 600;
    text-decoration: none;
  }
  .cm :global(.cm-content .md-h5) {
    font-weight: 600;
    font-style: italic;
    text-decoration: none;
  }
  .cm :global(.cm-content .md-h6) {
    font-weight: 600;
    text-decoration: none;
    /* A level-six heading in a note is usually a label, not a title. */
    color: color-mix(in srgb, currentColor 72%, transparent);
  }
  .cm :global(.md-strong) {
    font-weight: 700;
  }
  .cm :global(.md-em) {
    font-style: italic;
  }
  .cm :global(.md-strike) {
    text-decoration: line-through;
  }
  .cm :global(.md-code) {
    background: color-mix(in srgb, currentColor 10%, transparent);
    border-radius: 3px;
  }
  .cm :global(.md-link) {
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .cm :global(.md-quote) {
    color: color-mix(in srgb, currentColor 78%, transparent);
    font-style: italic;
  }
  .cm :global(.md-list) {
    /* The bullet or number itself. Ink enough to see, quiet enough not to shout over the item. */
    color: color-mix(in srgb, currentColor 65%, transparent);
  }
  .cm :global(.md-meta) {
    /* `#`, `**`, `` ` ``, `>`: present, faded. See `markdownStyle.ts` for why not hidden. */
    color: color-mix(in srgb, currentColor 42%, transparent);
  }
  .cm :global(.cm-jott-box) {
    /* A task's box ticks on click (`clickBox`), so it looks clickable. */
    cursor: pointer;
  }
  .cm :global(.cm-jott-match) {
    /* A tint of the ink rather than a fixed yellow, so it reads on both papers (see the palette tests). */
    background: color-mix(in srgb, currentColor 24%, transparent);
    border-radius: 2px;
  }
  .cm :global(.cm-jott-find) {
    background: color-mix(in srgb, var(--accent) 22%, transparent);
    border-radius: 2px;
  }
  .cm :global(.cm-jott-find-active) {
    background: color-mix(in srgb, #e5a00d 45%, transparent);
    box-shadow: 0 0 0 1px color-mix(in srgb, #e5a00d 75%, transparent);
    border-radius: 2px;
  }
  .cm :global(.cm-jott-image-wrap) {
    display: block;
    margin: 0.35rem 0 0.5rem;
  }
  .cm :global(.cm-jott-inline-image) {
    max-width: 100%;
    max-height: 360px;
    height: auto;
    border-radius: 6px;
    border: 1px solid var(--line);
    display: block;
  }
  .drop-overlay {
    position: absolute;
    inset: 8px;
    z-index: 20;
    pointer-events: none;
    border: 2px dashed var(--accent);
    border-radius: 10px;
    background: color-mix(in srgb, var(--accent) 8%, transparent);
    display: grid;
    place-items: center;
    font-size: 13.5px;
    font-weight: 500;
    color: var(--ink);
  }
  .drop-overlay span {
    padding: 8px 14px;
    border-radius: 8px;
    background: var(--paper);
    box-shadow: 0 4px 16px rgb(0 0 0 / 12%);
  }
  .cm :global(.cm-gutters) {
    background: var(--paper);
    color: color-mix(in srgb, currentColor 55%, transparent);
  }
  .cm :global(.cm-activeLine),
  .cm :global(.cm-activeLineGutter) {
    /* A tint of the ink, not a fixed grey, so the current line reads on both papers. */
    background: color-mix(in srgb, currentColor 6%, transparent);
  }
  .cm :global(.cm-scroller) {
    font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
    line-height: 1.5;
  }
  .banner {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.35rem 0.75rem;
    background: color-mix(in srgb, #b8863b 16%, transparent);
    font-size: 0.8125rem;
  }
  .banner button {
    border: 1px solid color-mix(in srgb, currentColor 25%, transparent);
    background: none;
    color: inherit;
    font: inherit;
    padding: 0.05rem 0.45rem;
    cursor: default;
  }
  @media (prefers-color-scheme: dark) {
    /* The same amber, mixed into dark paper, goes mud-brown; the brighter one keeps the banner reading as "worth
       noticing" rather than as a stain. */
    .banner {
      background: color-mix(in srgb, #d9a441 20%, transparent);
    }
  }
</style>
