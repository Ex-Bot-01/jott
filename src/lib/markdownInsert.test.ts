import { describe, expect, it } from 'vitest'
import { applied, applyBlock, headingLevel, nextFootnote, setHeading } from './markdownInsert'

const run = (text: string, from: number, to: number, fn: (t: string, s: { from: number; to: number }) => ReturnType<typeof applyBlock>) => {
  const result = fn(text, { from, to })
  return result === null ? null : { text: applied(text, result), anchor: result.anchor, head: result.head }
}

describe('heading levels', () => {
  it('sets, changes and removes the level of every touched line, leaving blank lines alone', () => {
    expect(run('one\n\n## two', 0, 9, (t, s) => setHeading(t, s, 1))?.text).toBe('# one\n\n# two')
    expect(run('### Title', 2, 2, (t, s) => setHeading(t, s, 0))?.text).toBe('Title')
    expect(run('# Same', 0, 0, (t, s) => setHeading(t, s, 1))).toBeNull()
  })

  it('reads the level the caret is on', () => {
    expect(headingLevel('text\n### Three', 7)).toBe(3)
    expect(headingLevel('#hashtag', 1)).toBe(0)
  })
})

describe('block marks', () => {
  it('numbers a selection, replacing bullets, and takes the numbers off again', () => {
    const on = run('- milk\n- [ ] eggs\n\nbread', 0, 23, (t, s) => applyBlock(t, s, 'numbered'))!
    expect(on.text).toBe('1. milk\n2. eggs\n\n3. bread')
    expect(run(on.text, 0, on.text.length, (t, s) => applyBlock(t, s, 'numbered'))?.text).toBe('milk\neggs\n\nbread')
  })

  it('quotes and unquotes whole lines', () => {
    const on = run('a\n\nb', 0, 4, (t, s) => applyBlock(t, s, 'quote'))!
    expect(on.text).toBe('> a\n>\n> b')
    expect(run(on.text, 0, on.text.length, (t, s) => applyBlock(t, s, 'quote'))?.text).toBe('a\n\nb')
  })

  it('fences a selection, unfences a fenced one, and opens an empty block at the caret', () => {
    expect(run('let a\nlet b\nafter', 0, 11, (t, s) => applyBlock(t, s, 'codeblock'))?.text).toBe('```\nlet a\nlet b\n```\nafter')
    expect(run('```\nx\n```', 0, 9, (t, s) => applyBlock(t, s, 'codeblock'))?.text).toBe('x')
    const empty = run('Para', 4, 4, (t, s) => applyBlock(t, s, 'codeblock'))!
    expect(empty.text).toBe('Para\n\n```\n\n```')
    expect(empty.anchor).toBe(10)
  })
})

describe('inserted blocks', () => {
  it('puts a table below the paragraph with the blank lines a table needs, its first header selected', () => {
    const out = run('Intro\nNext', 2, 2, (t, s) => applyBlock(t, s, 'table'))!
    expect(out.text).toBe('Intro\n\n| Column 1 | Column 2 |\n| --- | --- |\n|  |  |\n\nNext')
    expect(out.text.slice(out.anchor, out.head)).toBe('Column 1')
  })

  it('uses an empty line in place, and keeps a rule from turning the paragraph above into a heading', () => {
    expect(run('Text\n', 5, 5, (t, s) => applyBlock(t, s, 'rule'))?.text).toBe('Text\n\n---')
    expect(run('Text', 4, 4, (t, s) => applyBlock(t, s, 'rule'))?.text).toBe('Text\n\n---')
    expect(run('', 0, 0, (t, s) => applyBlock(t, s, 'rule'))?.text).toBe('---')
  })

  it('writes a footnote reference at the caret and its definition at the end, with the next free label', () => {
    expect(nextFootnote('a[^1] b[^3] [^x]')).toBe('2')
    const out = run('A claim.\nMore.\n', 8, 8, (t, s) => applyBlock(t, s, 'footnote'))!
    expect(out.text).toBe('A claim.[^1]\nMore.\n\n[^1]: ')
    expect(out.anchor).toBe(out.text.length)
  })
})
