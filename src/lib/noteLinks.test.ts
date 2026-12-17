import { describe, expect, it } from 'vitest'
import { linkGoal, wikilinkGoal } from './noteLinks'
import type { NodeEntry } from './ipc'

const node = (rel: string, kind = 'Note') => ({ rel, kind, size: 1, mtimeMs: 0, state: null }) as unknown as NodeEntry

describe('where a link in the rendered note goes', () => {
  it('resolves relative and root links the way OKF does, and refuses to leave the folder', () => {
    expect(linkGoal('../kestrel.md', 'daily/today.md')).toEqual({ kind: 'note', rel: 'kestrel.md' })
    expect(linkGoal('<field log/2026 11.md#Heading>', 'a.md')).toEqual({ kind: 'note', rel: 'field log/2026 11.md' })
    expect(linkGoal('/projects/x.md', 'daily/today.md')).toEqual({ kind: 'note', rel: 'projects/x.md' })
    expect(linkGoal('a%20b.md', 'x/y.md')).toEqual({ kind: 'note', rel: 'x/a b.md' })
    expect(linkGoal('../../etc/passwd', 'daily/today.md')).toEqual({ kind: 'none' })
  })

  it('opens only web and mail addresses outside, and scrolls to anchors', () => {
    expect(linkGoal('https://example.com/a', 'a.md')).toEqual({ kind: 'external', url: 'https://example.com/a' })
    expect(linkGoal('mailto:a@b.c', 'a.md').kind).toBe('external')
    expect(linkGoal('file:///C:/Windows', 'a.md')).toEqual({ kind: 'none' })
    expect(linkGoal('#src', 'a.md')).toEqual({ kind: 'anchor', id: 'src' })
  })

  it('finds the note a wikilink names, preferring the linking note’s folder', () => {
    const nodes = [node('kestrel.md'), node('daily/log.md'), node('projects/log.md'), node('daily', 'Folder')]
    expect(wikilinkGoal('Kestrel', nodes, 'x.md')).toBe('kestrel.md')
    expect(wikilinkGoal('log#Morning', nodes, 'daily/today.md')).toBe('daily/log.md')
    expect(wikilinkGoal('log', nodes, 'other.md')).toBeNull()
    expect(wikilinkGoal('projects/log', nodes, 'other.md')).toBe('projects/log.md')
  })
})
