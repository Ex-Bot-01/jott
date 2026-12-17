/**
 * The toolbar's block actions beyond the selection bubble's seven: heading levels, numbered lists, quotes, code
 * blocks, tables, footnotes and rules. Every one writes portable markdown — CommonMark with GFM tables and footnotes,
 * the dialect OKF v0.3 §4.2 names — and nothing Jott invented.
 *
 * Same contract as `markdownEdit.ts`: text and selection in, changes out, nothing outside the touched lines rewritten.
 * A change list rather than one range because a footnote edits two places; the selection is in the coordinates of
 * the document after the changes, which is how CodeMirror reads a transaction's selection.
 */
import type { Sel } from './markdownEdit'

export interface Change {
  from: number
  to: number
  insert: string
}

export interface Changes {
  changes: Change[]
  anchor: number
  head: number
}

export type BlockKind = 'numbered' | 'quote' | 'codeblock' | 'table' | 'footnote' | 'rule'

interface Span {
  start: number
  end: number
  lines: string[]
}

/** Whole lines touched by the selection. A selection that ends at the very start of a line has not chosen it. */
function span(text: string, sel: Sel): Span {
  const from = Math.min(sel.from, sel.to)
  let to = Math.max(sel.from, sel.to)
  if (to > from && text.charAt(to - 1) === '\n') to -= 1
  const start = text.lastIndexOf('\n', from - 1) + 1
  const next = text.indexOf('\n', to)
  const end = next === -1 ? text.length : next
  return { start, end, lines: text.slice(start, end).split('\n') }
}

function replaceLines(s: Span, lines: string[]): Changes | null {
  const insert = lines.join('\n')
  if (insert === s.lines.join('\n')) return null
  const caret = s.start + insert.length
  return { changes: [{ from: s.start, to: s.end, insert }], anchor: caret, head: caret }
}

const HEADING = /^#{1,6}[ \t]+/
const BULLET = /^(\s*)[-*+][ \t]+(\[[ xX]\][ \t]+)?/
const NUMBERED = /^(\s*)\d{1,9}[.)][ \t]+/

/** Every touched line becomes a heading of `level`, or a paragraph at 0. */
export function setHeading(text: string, sel: Sel, level: number): Changes | null {
  const s = span(text, sel)
  const prefix = level > 0 ? `${'#'.repeat(Math.min(6, level))} ` : ''
  return replaceLines(
    s,
    s.lines.map((line) => (line.trim() === '' ? line : prefix + line.replace(HEADING, ''))),
  )
}

/** The heading level of the caret's line, 0 for none. */
export function headingLevel(text: string, pos: number): number {
  const start = text.lastIndexOf('\n', pos - 1) + 1
  return /^(#{1,6})[ \t]/.exec(text.slice(start, start + 8))?.[1].length ?? 0
}

function numbered(s: Span): string[] {
  const filled = s.lines.filter((l) => l.trim() !== '')
  if (filled.length > 0 && filled.every((l) => NUMBERED.test(l))) return s.lines.map((l) => l.replace(NUMBERED, '$1'))
  let n = 0
  return s.lines.map((l) => {
    if (l.trim() === '') return l
    n += 1
    const indent = /^\s*/.exec(l)![0]
    return `${indent}${n}. ${l.replace(BULLET, '').replace(NUMBERED, '').trimStart()}`
  })
}

function quoted(s: Span): string[] {
  const filled = s.lines.filter((l) => l.trim() !== '')
  if (filled.length > 0 && s.lines.every((l) => l.startsWith('>'))) return s.lines.map((l) => l.replace(/^>[ \t]?/, ''))
  return s.lines.map((l) => (l.trim() === '' ? '>' : `> ${l}`))
}

/** A new block below the caret's line — or in its place when the line is empty — with the blank lines markdown needs
 *  around it, and `[selFrom, selTo)` of the block selected. */
function insertBlock(text: string, sel: Sel, block: string, selFrom: number, selTo: number): Changes {
  const caret = Math.max(sel.from, sel.to)
  const lineStart = text.lastIndexOf('\n', caret - 1) + 1
  const nl = text.indexOf('\n', caret)
  const lineEnd = nl === -1 ? text.length : nl
  const blank = text.slice(lineStart, lineEnd).trim() === ''
  const nextLineEnd = lineEnd < text.length ? (text.indexOf('\n', lineEnd + 1) === -1 ? text.length : text.indexOf('\n', lineEnd + 1)) : -1
  const nextFilled = nextLineEnd !== -1 && text.slice(lineEnd + 1, nextLineEnd).trim() !== ''
  let from: number
  let to: number
  let before: string
  if (blank) {
    from = lineStart
    to = lineEnd
    const prevStart = lineStart > 0 ? text.lastIndexOf('\n', lineStart - 2) + 1 : -1
    before = prevStart !== -1 && text.slice(prevStart, lineStart - 1).trim() !== '' ? '\n' : ''
  } else {
    from = lineEnd
    to = lineEnd
    before = '\n\n'
  }
  const after = nextFilled ? '\n' : ''
  const at = from + before.length
  return { changes: [{ from, to, insert: before + block + after }], anchor: at + selFrom, head: at + selTo }
}

function codeBlock(text: string, sel: Sel): Changes | null {
  const s = span(text, sel)
  if (s.lines.length >= 2 && /^(```|~~~)/.test(s.lines[0]) && /^(```|~~~)\s*$/.test(s.lines[s.lines.length - 1])) {
    return replaceLines(s, s.lines.slice(1, -1))
  }
  if (sel.from !== sel.to) {
    const insert = ['```', ...s.lines, '```'].join('\n')
    return { changes: [{ from: s.start, to: s.end, insert }], anchor: s.start + 3, head: s.start + 3 }
  }
  return insertBlock(text, sel, '```\n\n```', 4, 4)
}

/** The smallest numeric footnote label the note does not use yet. */
export function nextFootnote(text: string): string {
  const used = new Set([...text.matchAll(/\[\^([^\]\s]+)\]/g)].map((m) => m[1]))
  let n = 1
  while (used.has(String(n))) n += 1
  return String(n)
}

function footnote(text: string, sel: Sel): Changes {
  const label = nextFootnote(text)
  const at = Math.max(sel.from, sel.to)
  const ref = `[^${label}]`
  const definition = `${text.endsWith('\n') || text === '' ? '' : '\n'}\n[^${label}]: `
  const end = text.length + ref.length + definition.length
  return {
    changes: [
      { from: at, to: at, insert: ref },
      { from: text.length, to: text.length, insert: definition },
    ],
    anchor: end,
    head: end,
  }
}

const TABLE = '| Column 1 | Column 2 |\n| --- | --- |\n|  |  |'

export function applyBlock(text: string, sel: Sel, kind: BlockKind): Changes | null {
  switch (kind) {
    case 'numbered':
      return replaceLines(span(text, sel), numbered(span(text, sel)))
    case 'quote':
      return replaceLines(span(text, sel), quoted(span(text, sel)))
    case 'codeblock':
      return codeBlock(text, sel)
    case 'table':
      return insertBlock(text, sel, TABLE, 2, 10)
    case 'footnote':
      return footnote(text, sel)
    case 'rule':
      return insertBlock(text, sel, '---', 3, 3)
  }
}

/** The changes applied to a string: what the editor will hold afterwards. For tests and for checking a result. */
export function applied(text: string, result: Changes): string {
  let out = text
  for (const change of [...result.changes].sort((a, b) => b.from - a.from)) {
    out = out.slice(0, change.from) + change.insert + out.slice(change.to)
  }
  return out
}
