/**
 * Session navigation history (Back / Forward across opened notes) and document heading outline extraction.
 */

export interface NavStack {
  entries: string[]
  index: number
}

export const EMPTY_NAV: NavStack = { entries: [], index: -1 }
const MAX_HISTORY = 100

export function pushNav(stack: NavStack, rel: string): NavStack {
  if (!rel) return stack
  if (stack.index >= 0 && stack.entries[stack.index] === rel) return stack
  const kept = stack.entries.slice(0, stack.index + 1)
  kept.push(rel)
  const trimmed = kept.length > MAX_HISTORY ? kept.slice(kept.length - MAX_HISTORY) : kept
  return { entries: trimmed, index: trimmed.length - 1 }
}

export function canGoBack(stack: NavStack): boolean {
  return stack.index > 0
}

export function canGoForward(stack: NavStack): boolean {
  return stack.index >= 0 && stack.index < stack.entries.length - 1
}

export function stepNav(stack: NavStack, delta: -1 | 1): { stack: NavStack; rel: string | null } {
  const nextIndex = stack.index + delta
  if (nextIndex < 0 || nextIndex >= stack.entries.length) {
    return { stack, rel: null }
  }
  return {
    stack: { entries: stack.entries, index: nextIndex },
    rel: stack.entries[nextIndex],
  }
}

export function renameInNav(stack: NavStack, from: string, to: string): NavStack {
  const prefix = `${from}/`
  const entries = stack.entries.map((rel) => {
    if (rel === from) return to
    if (rel.startsWith(prefix)) return `${to}/${rel.slice(prefix.length)}`
    return rel
  })
  return { entries, index: stack.index }
}

export function removeFromNav(stack: NavStack, deleted: string): NavStack {
  const prefix = `${deleted}/`
  const entries: string[] = []
  let index = stack.index
  stack.entries.forEach((rel, i) => {
    if (rel === deleted || rel.startsWith(prefix)) {
      if (i <= stack.index) index--
    } else {
      entries.push(rel)
    }
  })
  if (entries.length === 0) return EMPTY_NAV
  return { entries, index: Math.max(0, Math.min(entries.length - 1, index)) }
}

export interface OutlineHeading {
  line: number
  level: number
  text: string
}

/** Extract ATX headings (`#`..`######`) outside YAML frontmatter and fenced code blocks. */
export function extractHeadings(markdownText: string): OutlineHeading[] {
  const lines = markdownText.split(/\r?\n/)
  let startLine = 0
  if (lines[0] === '---' && lines.length > 1 && /^[a-zA-Z0-9_#-]+/.test(lines[1])) {
    for (let i = 1; i < lines.length; i++) {
      if (lines[i].trim() === '---') {
        startLine = i + 1
        break
      }
    }
  }

  const out: OutlineHeading[] = []
  let inFence = false
  for (let i = startLine; i < lines.length; i++) {
    const raw = lines[i]
    const trimmed = raw.trimStart()
    if (trimmed.startsWith('```') || trimmed.startsWith('~~~')) {
      inFence = !inFence
      continue
    }
    if (inFence) continue
    const m = /^(#{1,6})[ \t]+(.+?)(?:[ \t]+#+[ \t]*)?$/.exec(raw)
    if (m) {
      const clean = m[2].replace(/\*\*|__|~~|`/g, '').replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').trim()
      if (clean) {
        out.push({ line: i + 1, level: m[1].length, text: clean })
      }
    }
  }
  return out
}

export interface TextMatchRange {
  from: number
  to: number
  line: number
}

/** Case-insensitive literal matches inside a note for the Ctrl+F in-note find bar. */
export function findInText(docText: string, query: string): TextMatchRange[] {
  if (!query) return []
  const needle = query.toLowerCase()
  const hay = docText.toLowerCase()
  const out: TextMatchRange[] = []
  let pos = 0
  let line = 1
  let scanLinePos = 0

  while (pos <= hay.length - needle.length) {
    const idx = hay.indexOf(needle, pos)
    if (idx < 0) break
    while (scanLinePos < idx) {
      if (docText.charCodeAt(scanLinePos) === 10) line++
      scanLinePos++
    }
    out.push({ from: idx, to: idx + needle.length, line })
    pos = idx + Math.max(1, needle.length)
  }
  return out
}
