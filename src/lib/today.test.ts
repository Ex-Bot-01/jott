import { describe, expect, it } from 'vitest'
import type { Item } from './ipc'
import {
  addDays,
  alsoOpen,
  buildTree,
  DEFAULT_WINDOW_DAYS,
  firstSeen,
  isTodayFile,
  localDay,
  openSinceLabel,
  readWindowDays,
  WINDOW_KEY,
} from './today'

function item(over: Partial<Item>): Item {
  return {
    path: 'daily/2026-11-30.md',
    title: null,
    line: 1,
    text: 't',
    state: 'open',
    anchor: null,
    depth: 0,
    parentLine: null,
    date: '2026-11-30',
    dateSource: 'frontmatter',
    ...over,
  }
}

describe('days', () => {
  it('reads the local calendar, not UTC', () => {
    expect(localDay(new Date(2026, 10, 30, 0, 5))).toBe('2026-11-30')
  })
  it('crosses month and year ends', () => {
    expect(addDays('2026-12-31', 1)).toBe('2027-01-01')
    expect(addDays('2026-03-01', -1)).toBe('2026-02-28')
    expect(addDays('2026-11-30', -14)).toBe('2026-11-16')
  })
  it('knows which files are today’s', () => {
    expect(isTodayFile('daily/2026-11-30.md', '2026-11-30')).toBe(true)
    expect(isTodayFile('daily/2026-11-30-call.md', '2026-11-30')).toBe(true)
    expect(isTodayFile('daily/2026-11-300.md', '2026-11-30')).toBe(false)
    expect(isTodayFile('notes/2026-11-30.md', '2026-11-30')).toBe(false)
  })
})

describe('buildTree', () => {
  it('nests by parent line within one note, in line order', () => {
    const tree = buildTree([
      item({ line: 9, text: 'b' }),
      item({ line: 7, text: 'a1', depth: 1, parentLine: 6 }),
      item({ line: 6, text: 'a' }),
      item({ path: 'daily/2026-11-30-x.md', line: 7, text: 'other', depth: 1, parentLine: 6 }),
    ])
    expect(tree.map((n) => n.item.text)).toEqual(['a', 'b', 'other'])
    expect(tree[0].children.map((n) => n.item.text)).toEqual(['a1'])
  })
  it('keeps a child whose parent np did not report', () => {
    const tree = buildTree([item({ line: 7, text: 'orphan', depth: 1, parentLine: 6 })])
    expect(tree.map((n) => n.item.text)).toEqual(['orphan'])
  })
})

describe('open since', () => {
  it('is the earliest written day of the anchor', () => {
    const seen = firstSeen([
      item({ anchor: 't-a', date: '2026-11-30' }),
      item({ anchor: 't-a', date: '2026-11-20' }),
      item({ anchor: 't-a', date: '2026-11-01', dateSource: 'mtime' }),
      item({ anchor: null, date: '2026-10-01' }),
    ])
    expect(seen.get('t-a')).toBe('2026-11-20')
    expect(seen.size).toBe(1)
  })
  it('says nothing for a task new today', () => {
    expect(openSinceLabel(undefined, '2026-11-30')).toBeNull()
    expect(openSinceLabel('2026-11-30', '2026-11-30')).toBeNull()
    expect(openSinceLabel('2026-11-29', '2026-11-30')).toBe('since yesterday')
    expect(openSinceLabel('2026-11-20', '2026-11-30')).toBe('open 10 days')
  })
})

describe('alsoOpen', () => {
  it('leaves out today, done tasks and anything already on today’s list; one row per anchor, newest', () => {
    const rows = alsoOpen(
      [
        item({ anchor: 't-a', line: 3 }),
        item({ path: 'daily/2026-11-28.md', date: '2026-11-28', anchor: 't-a', text: 'carried' }),
        item({ path: 'daily/2026-11-20.md', date: '2026-11-20', anchor: 't-b', text: 'old copy' }),
        item({ path: 'daily/2026-11-25.md', date: '2026-11-25', anchor: 't-b', text: 'new copy' }),
        item({ path: 'p.md', date: '2026-11-26', text: 'done', state: 'done' }),
        item({ path: 'p.md', date: '2026-11-26', text: 'no id', line: 4 }),
      ],
      '2026-11-30',
    )
    expect(rows.map((r) => r.text)).toEqual(['no id', 'new copy'])
  })
})

describe('window setting', () => {
  it('falls back to the default for anything unreadable', () => {
    const store = (value: string | null) => ({ getItem: (k: string) => (k === WINDOW_KEY ? value : null) })
    expect(readWindowDays(store('30'))).toBe(30)
    expect(readWindowDays(store(null))).toBe(DEFAULT_WINDOW_DAYS)
    expect(readWindowDays(store('0'))).toBe(DEFAULT_WINDOW_DAYS)
    expect(readWindowDays(store('abc'))).toBe(DEFAULT_WINDOW_DAYS)
    expect(readWindowDays({ getItem: () => { throw new Error('no') } })).toBe(DEFAULT_WINDOW_DAYS)
    expect(readWindowDays(undefined)).toBe(DEFAULT_WINDOW_DAYS)
  })
})
