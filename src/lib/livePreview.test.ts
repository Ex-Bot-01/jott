import { describe, expect, it } from 'vitest'
import { EditorSelection, EditorState } from '@codemirror/state'
import { markdown } from '@codemirror/lang-markdown'
import { livePreviewRanges } from './livePreview'

function shown(doc: string, caret?: number): string {
  const state = EditorState.create({ doc, extensions: [markdown()], selection: EditorSelection.cursor(caret ?? doc.length) })
  const { hidden, boxes } = livePreviewRanges(state, 0, doc.length, true)
  let out = ''
  let pos = 0
  const cuts = [...hidden.map((h) => ({ ...h, with: '' })), ...boxes.map((b) => ({ from: b.from, to: b.to, with: b.checked ? '☑' : '☐' }))].sort((a, b) => a.from - b.from)
  for (const cut of cuts) {
    out += doc.slice(pos, cut.from) + cut.with
    pos = cut.to
  }
  return out + doc.slice(pos)
}

describe('live preview', () => {
  it('hides inline markers and heading hashes off the caret’s line', () => {
    expect(shown('# Title\n\nSome **bold**, _it_ and `code`.\n\n', 0)).toBe('# Title\n\nSome bold, it and code.\n\n')
    expect(shown('# Title\n\nSome **bold**.\n', 20)).toBe('Title\n\nSome **bold**.\n')
  })

  it('shows a link as its text, and leaves autolinks and code blocks alone', () => {
    expect(shown('See [the log](field/log.md) now.\n', 0), 'the caret’s own line stays raw').toBe('See [the log](field/log.md) now.\n')
    expect(shown('x\n\nSee [the log](field/log.md "Log") now.\n\n<https://e.com>\n\n```\n**x**\n```\n', 0)).toBe('x\n\nSee the log now.\n\n<https://e.com>\n\n```\n**x**\n```\n')
    expect(shown('x\n\nA [bracketed] word.\n', 0), 'brackets without an address are not a link to hide').toBe('x\n\nA [bracketed] word.\n')
  })

  it('draws task boxes except where the caret is', () => {
    expect(shown('- [ ] open\n- [x] done\n\nend', 22)).toBe('- ☐ open\n- ☑ done\n\nend')
    expect(shown('- [ ] open\n- [x] done\n\nend', 2)).toBe('- [ ] open\n- ☑ done\n\nend')
  })

  it('draws no box inside a code block, where a click would rewrite the code', () => {
    expect(shown('x\n\n```md\n- [ ] example\n```\n', 0)).toBe('x\n\n```md\n- [ ] example\n```\n')
  })

  it('hides wikilink brackets and carried-over task anchors off the caret line', () => {
    expect(shown('x\n\nSee [[field/log|the field log]] and [[inbox]].\n', 0)).toBe('x\n\nSee the field log and inbox.\n')
    expect(shown('x\n\n- [ ] Send offer ^t-7f3a\n', 0)).toBe('x\n\n- ☐ Send offer\n')
  })
})
