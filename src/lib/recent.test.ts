import { describe, expect, it } from 'vitest'
import { RECENT_MAX, loadRecent, pushRecent, renameRecent, saveRecent, whenChanged } from './recent'

function memory() {
  const data = new Map<string, string>()
  return { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v), data }
}

describe('recent notes', () => {
  it('moves a reopened note to the front and keeps at most RECENT_MAX', () => {
    let list: string[] = []
    for (let i = 0; i < RECENT_MAX + 3; i++) list = pushRecent(list, `n${i}.md`)
    list = pushRecent(list, `n${RECENT_MAX + 1}.md`)
    expect(list[0]).toBe(`n${RECENT_MAX + 1}.md`)
    expect(list).toHaveLength(RECENT_MAX)
    expect(new Set(list).size).toBe(RECENT_MAX)
  })

  it('keeps one list per folder', () => {
    const store = memory()
    saveRecent(store, 'C:\\a', ['x.md'])
    saveRecent(store, 'C:\\b', ['y.md'])
    expect(loadRecent(store, 'C:\\a')).toEqual(['x.md'])
    expect(loadRecent(store, 'C:\\b')).toEqual(['y.md'])
  })

  it('reads garbage and missing storage as an empty list', () => {
    const store = memory()
    store.setItem('jott.recent:C:\\a', '{nope')
    expect(loadRecent(store, 'C:\\a')).toEqual([])
    store.setItem('jott.recent:C:\\a', JSON.stringify(['ok.md', 3, null]))
    expect(loadRecent(store, 'C:\\a')).toEqual(['ok.md'])
    expect(loadRecent(null, 'C:\\a')).toEqual([])
  })

  it('keeps a renamed note in its place', () => {
    expect(renameRecent(['a.md', 'b.md', 'c.md'], 'b.md', 'd/b.md')).toEqual(['a.md', 'd/b.md', 'c.md'])
  })
})

describe('whenChanged', () => {
  const now = new Date(2026, 11, 2, 15, 0, 0).getTime()
  it('says recent changes in minutes', () => {
    expect(whenChanged(now - 20_000, now)).toBe('just now')
    expect(whenChanged(now - 5 * 60_000, now)).toBe('5 min ago')
  })
  it('says yesterday, and nothing for an unknown time', () => {
    expect(whenChanged(new Date(2026, 11, 1, 9, 0).getTime(), now)).toBe('yesterday')
    expect(whenChanged(null, now)).toBe('')
  })
})
