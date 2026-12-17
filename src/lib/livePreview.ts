/**
 * Live preview: the note's markdown with its markers hidden — `**`, `_`, `` ` ``, `~~`, the `#` of a heading, the
 * brackets and address of a link — except on the lines the selection touches, where every character comes back so it
 * can be edited. Task boxes become real checkboxes. The buffer is never changed by any of this; only what is drawn.
 *
 * The markers are found by CodeMirror's markdown parser, the same tree `markdownState.ts` asks, so what is hidden is
 * exactly what the parser calls syntax. A span that crosses a line break is never hidden: a replaced line break would
 * make the caret jump in ways nobody can predict.
 */
import { ensureSyntaxTree, syntaxTree } from '@codemirror/language'
import type { EditorState, Extension } from '@codemirror/state'
import { Decoration, EditorView, ViewPlugin, WidgetType, type DecorationSet, type ViewUpdate } from '@codemirror/view'
import { linkGoal } from './noteLinks'
import { toggledLine } from './taskToggle'
import { isRasterImageName, loadVaultImageUrl } from './vaultImages'

export interface Range {
  from: number
  to: number
}

/** Line numbers the selection is on. */
function activeLines(state: EditorState): Set<number> {
  const lines = new Set<number>()
  for (const range of state.selection.ranges) {
    const first = state.doc.lineAt(range.from).number
    const last = state.doc.lineAt(range.to).number
    for (let n = first; n <= last; n++) lines.add(n)
  }
  return lines
}

const TASK = /^(\s*(?:[-*+]|\d{1,9}[.)])\s+)\[([ xX])\]/
const TASK_ANCHOR = /( \^t-[0-9a-f]{4,12})\s*$/i
const WIKILINK_RE = /\[\[([^\]|\n]+)(?:\|([^\]\n]+))?\]\]/g
const MD_IMAGE_RE = /!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g

/** The ranges to hide and the task boxes to draw, between `from` and `to`. `complete` parses the whole range first,
 *  which a test wants and an editor on a long note does not. */
export function livePreviewRanges(
  state: EditorState,
  from = 0,
  to = state.doc.length,
  complete = false,
): {
  hidden: Range[]
  boxes: { from: number; to: number; checked: boolean }[]
  images: { pos: number; alt: string; href: string }[]
} {
  const active = activeLines(state)
  const doc = state.doc
  const isActive = (a: number, b: number) => active.has(doc.lineAt(a).number) || active.has(doc.lineAt(b).number)
  const hidden: Range[] = []
  const hide = (a: number, b: number) => {
    if (b > a && !doc.sliceString(a, b).includes('\n')) hidden.push({ from: a, to: b })
  }
  const tree = complete ? (ensureSyntaxTree(state, to, 5_000) ?? syntaxTree(state)) : syntaxTree(state)
  /** Blocks whose text is not markdown: no marker is hidden and no task box is drawn inside them. */
  const verbatim: Range[] = []
  const inlineCode: Range[] = []

  tree.iterate({
    from,
    to,
    enter(node) {
      if (node.name === 'FencedCode' || node.name === 'CodeBlock' || node.name === 'HTMLBlock' || node.name === 'Frontmatter') {
        verbatim.push({ from: node.from, to: node.to })
        return false
      }
      if (node.name === 'InlineCode') {
        inlineCode.push({ from: node.from, to: node.to })
      }
      if (isActive(node.from, node.to)) return
      switch (node.name) {
        case 'HeaderMark': {
          if (node.node.parent?.name.startsWith('ATXHeading')) {
            const after = doc.sliceString(node.to, node.to + 1) === ' ' ? 1 : 0
            hide(node.from, node.to + after)
          }
          break
        }
        case 'EmphasisMark':
        case 'StrikethroughMark':
          hide(node.from, node.to)
          break
        case 'CodeMark':
          if (node.node.parent?.name === 'InlineCode') hide(node.from, node.to)
          break
        case 'Link': {
          const marks = node.node.getChildren('LinkMark')
          // `[text](address)`: the opening bracket, and everything from the closing one to the end. Brackets with no
          // address after them (`[x]`, a reference) are left as written.
          if (marks.length >= 2 && doc.sliceString(node.from, node.from + 1) === '[' && doc.sliceString(marks[1].to, marks[1].to + 1) === '(') {
            hide(marks[0].from, marks[0].to)
            hide(marks[1].from, node.to)
          }
          break
        }
      }
    },
  })

  const boxes: { from: number; to: number; checked: boolean }[] = []
  const images: { pos: number; alt: string; href: string }[] = []
  for (let pos = from; pos <= to; ) {
    const line = doc.lineAt(pos)
    const inVerbatim = verbatim.some((v) => line.from >= v.from && line.from < v.to)
    if (!active.has(line.number) && !inVerbatim) {
      const m = TASK.exec(line.text)
      if (m) {
        boxes.push({ from: line.from + m[1].length, to: line.from + m[0].length, checked: m[2] !== ' ' })
        const anchorMatch = TASK_ANCHOR.exec(line.text)
        if (anchorMatch) {
          const start = line.from + anchorMatch.index
          hide(start, start + anchorMatch[1].length)
        }
      }
      for (const wm of line.text.matchAll(WIKILINK_RE)) {
        const idx = wm.index ?? 0
        const absStart = line.from + idx
        const absEnd = absStart + wm[0].length
        if (inlineCode.some((c) => absStart >= c.from && absEnd <= c.to)) continue
        if (wm[2] !== undefined) {
          // `[[target|alias]]` -> show only `alias`
          hide(absStart, absStart + 2 + wm[1].length + 1)
          hide(absEnd - 2, absEnd)
        } else {
          hide(absStart, absStart + 2)
          hide(absEnd - 2, absEnd)
        }
      }
      for (const im of line.text.matchAll(MD_IMAGE_RE)) {
        const idx = im.index ?? 0
        const absStart = line.from + idx
        const absEnd = absStart + im[0].length
        if (inlineCode.some((c) => absStart >= c.from && absEnd <= c.to)) continue
        images.push({ pos: absEnd, alt: im[1] ?? '', href: im[2] ?? '' })
      }
    }
    pos = line.to + 1
  }

  hidden.sort((a, b) => a.from - b.from || a.to - b.to)
  const merged: Range[] = []
  for (const r of hidden) {
    const last = merged[merged.length - 1]
    if (last && r.from <= last.to) last.to = Math.max(last.to, r.to)
    else merged.push({ ...r })
  }
  return { hidden: merged, boxes, images }
}

class Checkbox extends WidgetType {
  constructor(readonly checked: boolean) {
    super()
  }
  eq(other: Checkbox) {
    return other.checked === this.checked
  }
  toDOM(view: EditorView) {
    const box = document.createElement('input')
    box.type = 'checkbox'
    box.checked = this.checked
    box.className = 'cm-jott-check'
    box.setAttribute('aria-label', this.checked ? 'Done task' : 'Open task')
    box.addEventListener('mousedown', (event) => {
      event.preventDefault()
      if (!view.state.facet(EditorView.editable)) return
      const line = view.state.doc.lineAt(view.posAtDOM(box))
      const next = toggledLine(line.text)
      if (next !== null) view.dispatch({ changes: { from: line.from, to: line.to, insert: next }, userEvent: 'input.toggle' })
    })
    return box
  }
  ignoreEvent() {
    return true
  }
}

class InlineImageWidget extends WidgetType {
  constructor(
    readonly imageRel: string,
    readonly alt: string,
  ) {
    super()
  }
  eq(other: InlineImageWidget) {
    return other.imageRel === this.imageRel && other.alt === this.alt
  }
  toDOM() {
    const wrap = document.createElement('span')
    wrap.className = 'cm-jott-image-wrap'
    const img = document.createElement('img')
    img.className = 'cm-jott-inline-image'
    img.alt = this.alt || this.imageRel
    wrap.appendChild(img)
    void loadVaultImageUrl(this.imageRel).then((url) => {
      if (url && wrap.isConnected) img.src = url
      else if (wrap.isConnected) wrap.style.display = 'none'
    })
    return wrap
  }
  ignoreEvent() {
    return false
  }
}

function build(view: EditorView, fromRel: () => string | null): DecorationSet {
  const all: { from: number; to: number; deco: Decoration }[] = []
  const currentRel = fromRel()
  for (const { from, to } of view.visibleRanges) {
    const { hidden, boxes, images } = livePreviewRanges(view.state, from, to)
    for (const r of hidden) all.push({ ...r, deco: Decoration.replace({}) })
    for (const b of boxes) all.push({ from: b.from, to: b.to, deco: Decoration.replace({ widget: new Checkbox(b.checked) }) })
    if (currentRel !== null) {
      for (const img of images) {
        const goal = linkGoal(img.href, currentRel)
        if (goal.kind === 'note' && isRasterImageName(goal.rel)) {
          all.push({
            from: img.pos,
            to: img.pos,
            deco: Decoration.widget({ widget: new InlineImageWidget(goal.rel, img.alt), side: 1 }),
          })
        }
      }
    }
  }
  all.sort((a, b) => a.from - b.from || a.to - b.to)
  const kept: typeof all = []
  for (const r of all) {
    const last = kept[kept.length - 1]
    if (!last || r.from > last.to || (r.from === last.to && (r.from < r.to || last.from < last.to))) kept.push(r)
  }
  return Decoration.set(kept.map((r) => r.deco.range(r.from, r.to)), true)
}

export function livePreview(fromRel: () => string | null = () => null): Extension {
  return [
    ViewPlugin.fromClass(
      class {
        decorations: DecorationSet
        constructor(view: EditorView) {
          this.decorations = build(view, fromRel)
        }
        update(update: ViewUpdate) {
          if (update.docChanged || update.selectionSet || update.viewportChanged || syntaxTree(update.startState) !== syntaxTree(update.state)) {
            this.decorations = build(update.view, fromRel)
          }
        }
      },
      { decorations: (plugin) => plugin.decorations },
    ),
    EditorView.editorAttributes.of({ class: 'jott-live' }),
  ]
}
