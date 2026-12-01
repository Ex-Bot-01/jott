// Tab and Shift+Tab on a list item: move the item *with its sub-items* one level in or out.
//
// CodeMirror's own indent adds two spaces to the caret's line and nothing else. On a list that is two bugs at once:
// the item's children stay where they were, so they silently become siblings of the item that moved; and under a
// numbered item two spaces is not enough to nest at all (`1. ` puts its content at column 3). Here the target is
// taken from the list itself: in, to the previous sibling's content column; out, to the parent's own column.
//
// Pure on purpose — lines in, edits out — so the arithmetic is tested without a view. A caret that is not on a list
// item gets `null`, and the editor falls back to its ordinary indent.

/** One line's edit: delete `remove` characters at its start, then insert `insert` there. */
export interface LineEdit {
  line: number
  remove: number
  insert: string
}

const ITEM = /^([ \t]*)([-*+]|\d{1,9}[.)])( +|$)/

/** Columns of leading whitespace, a tab counting as 4 — note-processor's own rule for nesting. */
function indentOf(text: string): number {
  let cols = 0
  for (const ch of text) {
    if (ch === ' ') cols += 1
    else if (ch === '\t') cols += 4
    else break
  }
  return cols
}

function leadingLength(text: string): number {
  return text.length - text.trimStart().length
}

/** Where an item's text starts: its indent plus the marker and the spaces after it (`1. ` → 3, `- ` → 2). A task's
 *  `[ ]` is part of that text, so a child of `- [ ] x` sits at column 2, as markdown nests it. */
function contentColumn(text: string): number | null {
  const m = ITEM.exec(text)
  if (!m) return null
  return indentOf(m[1]) + m[2].length + Math.max(1, m[3].length)
}

const isBlank = (text: string) => text.trim() === ''

/** The lines that move with lines `from`..`to` (1-based): those, plus everything after them indented deeper than the
 *  first one — its sub-items and their continuation lines. A blank line comes along only when deeper text follows it. */
function block(lines: string[], from: number, to: number): number[] {
  const base = indentOf(lines[from - 1])
  let end = to
  for (let n = to + 1; n <= lines.length; n++) {
    const text = lines[n - 1]
    if (isBlank(text)) continue
    if (indentOf(text) > base) end = n
    else break
  }
  const out: number[] = []
  for (let n = from; n <= end; n++) out.push(n)
  return out
}

/** Re-indent `text` by `delta` columns, writing its whole leading whitespace as spaces. */
function shifted(line: number, text: string, delta: number): LineEdit | null {
  if (isBlank(text)) return null
  const now = indentOf(text)
  const next = Math.max(0, now + delta)
  if (next === now && !text.slice(0, leadingLength(text)).includes('\t')) return null
  return { line, remove: leadingLength(text), insert: ' '.repeat(next) }
}

/**
 * The edits for Tab (`direction` 1) or Shift+Tab (-1) with the selection on lines `from`..`to`.
 *
 * `null` means "not a list item — do what Tab normally does". An empty array means "a list item, but there is no level
 * to go to" (the first item of a list has nothing to nest under; a top-level item has nowhere to go out to): the key is
 * still taken, because two spaces in front of a first item would look nested and parse as nothing of the kind.
 */
export function listIndentEdits(lines: string[], from: number, to: number, direction: 1 | -1): LineEdit[] | null {
  const first = lines[from - 1]
  if (first === undefined || contentColumn(first) === null) return null
  const base = indentOf(first)

  let target: number | null = null
  for (let n = from - 1; n >= 1; n--) {
    const text = lines[n - 1]
    if (isBlank(text)) continue
    const indent = indentOf(text)
    const content = contentColumn(text)
    if (direction === 1) {
      // In: under the nearest earlier item at this item's own level.
      if (indent < base) break
      if (indent === base && content !== null) {
        target = content
        break
      }
    } else if (indent < base && content !== null) {
      // Out: to the column of the item this one is nested under.
      target = indent
      break
    }
  }
  if (target === null || target === base) return []

  const delta = target - base
  return block(lines, from, to)
    .map((n) => shifted(n, lines[n - 1], delta))
    .filter((edit): edit is LineEdit => edit !== null)
}
