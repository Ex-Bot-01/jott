import { describe, expect, it } from 'vitest'
import type { NodeEntry } from './ipc'
import { destination, linkContext, linkInsert, linkTargets, relativePath } from './linkComplete'

const node = (rel: string, mtimeMs = 0, kind: NodeEntry['kind'] = 'Note'): NodeEntry => ({ rel, kind, size: 1, mtimeMs, state: null })

describe('where a link is being typed', () => {
  it('opens on [[ and on ]( and nowhere else', () => {
    expect(linkContext('See [[kes')).toEqual({ kind: 'wiki', from: 4, query: 'kes' })
    expect(linkContext('See [[')).toEqual({ kind: 'wiki', from: 4, query: '' })
    expect(linkContext('See [the log](field')).toEqual({ kind: 'md', from: 14, query: 'field' })
    expect(linkContext('- [ ] task')).toBeNull()
    expect(linkContext('a [single bracket')).toBeNull()
    expect(linkContext('done [[x]] and more')).toBeNull()
    expect(linkContext('[x](a b')).toBeNull()
  })
})

describe('which notes are offered', () => {
  const nodes = [
    node('kestrel.md', 1),
    node('field-log/kestrel.md', 5),
    node('stormcock.md', 9),
    node('field-log', 9, 'Folder'),
    node('scratch.txt', 9, 'Attachment'),
    node('daily/2026-12-01.md', 3),
  ]
  it('puts names that start with the query first, newest first, and leaves the current note out', () => {
    expect(linkTargets(nodes, 'daily/2026-12-01.md', 'kes').map((t) => t.rel)).toEqual(['field-log/kestrel.md', 'kestrel.md'])
    expect(linkTargets(nodes, null, 'cock').map((t) => t.rel)).toEqual(['stormcock.md'])
    expect(linkTargets(nodes, null, 'field').map((t) => t.rel)).toEqual(['field-log/kestrel.md'])
  })
  it('offers only notes', () => {
    expect(linkTargets(nodes, 'kestrel.md', '').map((t) => t.rel)).toEqual(['stormcock.md', 'field-log/kestrel.md', 'daily/2026-12-01.md'])
  })
})

describe('what is written', () => {
  it('links relative to the note being written', () => {
    expect(relativePath('daily/2026-12-01.md', 'kestrel.md')).toBe('../kestrel.md')
    expect(relativePath('daily/a.md', 'daily/b.md')).toBe('b.md')
    expect(relativePath('kestrel.md', 'field-log/x.md')).toBe('field-log/x.md')
    expect(relativePath(null, 'a/b.md')).toBe('a/b.md')
  })
  it('brackets a path np would otherwise misread', () => {
    expect(destination('my note.md')).toBe('<my note.md>')
    expect(destination('plain.md')).toBe('plain.md')
  })
  it('turns [[ into a standard markdown link, and ]( into just the path', () => {
    const target = { rel: 'field-log/my day.md', name: 'my day', folder: 'field-log' }
    expect(linkInsert('wiki', 'daily/x.md', target)).toBe('[my day](<../field-log/my day.md>)')
    expect(linkInsert('md', 'daily/x.md', target)).toBe('<../field-log/my day.md>')
  })
})
