import { describe, expect, it } from 'vitest'
import { listIndentEdits, listIndentLines, renumberRun, type LineEdit } from './listIndent'

/** Apply edits to a document and return its text, so each case reads as before → after. */
function apply(doc: string, line: number, direction: 1 | -1, to = line): string | null {
  const lines = doc.split('\n')
  const edits = listIndentEdits(lines, line, to, direction)
  if (edits === null) return null
  for (const edit of edits as LineEdit[]) {
    const text = lines[edit.line - 1]
    lines[edit.line - 1] = edit.insert + text.slice(edit.remove)
  }
  return lines.join('\n')
}

describe('Tab on a list item', () => {
  it('nests the item under its previous sibling, sub-items included', () => {
    const doc = '- a\n- b\n  - b1\n    - b2\n- c'
    expect(apply(doc, 2, 1)).toBe('- a\n  - b\n    - b1\n      - b2\n- c')
  })

  it('uses a numbered parent’s content column, which two spaces would not reach', () => {
    expect(apply('1. first\n2. second', 2, 1)).toBe('1. first\n   2. second')
  })

  it('nests a task under a task at column 2', () => {
    expect(apply('- [ ] task\n- [ ] sub ^t-7f3a', 2, 1)).toBe('- [ ] task\n  - [ ] sub ^t-7f3a')
  })

  it('takes the key but changes nothing on the first item of a list', () => {
    expect(apply('Intro\n\n- only', 3, 1)).toBe('Intro\n\n- only')
  })

  it('carries continuation lines and blank lines inside the item', () => {
    const doc = '- a\n- b\n  more of b\n\n  - b1\n- c'
    expect(apply(doc, 2, 1)).toBe('- a\n  - b\n    more of b\n\n    - b1\n- c')
  })

  it('moves every selected sibling together', () => {
    expect(apply('- a\n- b\n- c', 2, 1, 3)).toBe('- a\n  - b\n  - c')
  })

  it('leaves a line that is not a list item to the ordinary indent', () => {
    expect(apply('just text', 1, 1)).toBeNull()
    expect(apply('# Heading', 1, 1)).toBeNull()
  })

  it('writes tab-indented sub-items back as spaces at the new depth', () => {
    expect(apply('- a\n- b\n\t- b1', 2, 1)).toBe('- a\n  - b\n      - b1')
  })
})

describe('Shift+Tab on a list item', () => {
  it('moves the item and its sub-items out to the parent’s column', () => {
    const doc = '- a\n  - b\n    - b1\n  - c'
    expect(apply(doc, 2, -1)).toBe('- a\n- b\n  - b1\n  - c')
  })

  it('comes out of a numbered parent by its full width', () => {
    expect(apply('1. first\n   2. second', 2, -1)).toBe('1. first\n2. second')
  })

  it('takes the key but changes nothing on a top-level item', () => {
    expect(apply('- a\n- b', 2, -1)).toBe('- a\n- b')
  })
})

describe('renumbering a numbered list around a move', () => {
  const run = (doc: string, line: number, direction: 1 | -1) => {
    const lines = doc.split('\n')
    const out = listIndentLines(lines, line, line, direction)
    if (out === null) return null
    for (const [n, text] of out) lines[n - 1] = text
    return lines.join('\n')
  }
  it('a nested item starts its own list at 1, and the list it left closes the gap', () => {
    expect(run('1. a\n2. b\n3. c', 2, 1)).toBe('1. a\n   1. b\n2. c')
  })
  it('an item moved out continues the outer list, and the inner one closes up', () => {
    expect(run('1. a\n   1. x\n   2. y\n2. b', 3, -1)).toBe('1. a\n   1. x\n2. y\n3. b')
  })
  it('keeps the first number and the delimiter as written', () => {
    expect(renumberRun(['4) a', '9) b', '   - sub', '5) c'], 1)).toEqual(new Map([[2, '5) b'], [4, '6) c']]))
  })
  it('leaves bullets alone', () => {
    expect(run('- a\n- b\n- c', 2, 1)).toBe('- a\n  - b\n- c')
  })
})
