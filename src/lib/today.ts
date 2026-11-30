// The start page's arithmetic, kept out of the component so it can be tested without a window.
//
// np answers with flat rows; the page shows a tree, an age per task and a second list of what else is open. All of
// that is computed here from np's own fields — nothing about a task's age or place is ever written into a note.

import type { Item } from './ipc'

export interface TaskNode {
  item: Item
  children: TaskNode[]
}

/** The local calendar day of `now`, `YYYY-MM-DD`. Local, not UTC: just after midnight is already tomorrow to the
 *  person at the keyboard, wherever the machine's clock says Greenwich is. */
export function localDay(now: Date = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`
}

/** `day` moved by `n` calendar days. Computed at noon UTC so no daylight-saving shift can land on another date. */
export function addDays(day: string, n: number): string {
  const [y, m, d] = day.split('-').map(Number)
  const at = new Date(Date.UTC(y, m - 1, d, 12) + n * 86_400_000)
  return at.toISOString().slice(0, 10)
}

/** Today's main daily file. */
export function todayRel(today: string): string {
  return `daily/${today}.md`
}

/** Whether `path` is one of today's daily notes: the main file or a further one (`daily/<today>-….md`). */
export function isTodayFile(path: string, today: string): boolean {
  return path === todayRel(today) || (path.startsWith(`daily/${today}-`) && path.endsWith('.md'))
}

/** Rows into a forest, per note (a day's main file first), in line order. A row whose parent np did not report (done, filtered out) stands at
 *  the top rather than disappearing with it. */
export function buildTree(items: Item[]): TaskNode[] {
  const roots: TaskNode[] = []
  const byKey = new Map<string, TaskNode>()
  // Compared without `.md`, so a day's main file reads before its further notes (`-` sorts before `.`).
  const stem = (path: string) => path.replace(/\.md$/, '')
  const ordered = [...items].sort((a, b) =>
    a.path === b.path ? a.line - b.line : stem(a.path) < stem(b.path) ? -1 : 1,
  )
  for (const item of ordered) {
    const node: TaskNode = { item, children: [] }
    byKey.set(`${item.path}\u0000${item.line}`, node)
    const parent = item.parentLine === null ? undefined : byKey.get(`${item.path}\u0000${item.parentLine}`)
    if (parent) parent.children.push(node)
    else roots.push(node)
  }
  return roots
}

/** The earliest written day each anchor appears on. A carried task keeps its ID, so this is the day it was first
 *  noted down; an mtime day is a guess and does not count. */
export function firstSeen(items: Item[]): Map<string, string> {
  const seen = new Map<string, string>()
  for (const item of items) {
    if (!item.anchor || item.dateSource === 'mtime') continue
    const known = seen.get(item.anchor)
    if (known === undefined || item.date < known) seen.set(item.anchor, item.date)
  }
  return seen
}

/** "open since" in words, or null for a task that is new today. */
export function openSinceLabel(since: string | undefined, today: string): string | null {
  if (!since || since >= today) return null
  if (since === addDays(today, -1)) return 'since yesterday'
  const days = Math.round((Date.parse(`${today}T12:00:00Z`) - Date.parse(`${since}T12:00:00Z`)) / 86_400_000)
  return `open ${days} days`
}

/** Open tasks outside today's daily notes, newest first, one row per task: a task carried under the same ID shows
 *  once (its newest copy), and a task already on today's list does not show here at all. */
export function alsoOpen(items: Item[], today: string): Item[] {
  const onToday = new Set(items.filter((i) => isTodayFile(i.path, today) && i.anchor).map((i) => i.anchor as string))
  const shown = new Set<string>()
  const out: Item[] = []
  const newest = [...items].sort((a, b) =>
    a.date !== b.date ? (a.date < b.date ? 1 : -1) : a.path !== b.path ? (a.path < b.path ? -1 : 1) : a.line - b.line,
  )
  for (const item of newest) {
    if (item.state !== 'open' || isTodayFile(item.path, today)) continue
    if (item.anchor) {
      if (onToday.has(item.anchor) || shown.has(item.anchor)) continue
      shown.add(item.anchor)
    }
    out.push(item)
  }
  return out
}

/** How many days back "Also open" looks. Remembered per app, like the search choices. */
export const WINDOW_KEY = 'jott.today.windowDays'
export const DEFAULT_WINDOW_DAYS = 14

/** A stored value this version cannot read, or a storage that throws, is the default — never zero days. */
export function readWindowDays(store: Pick<Storage, 'getItem'> | undefined): number {
  try {
    const raw = store?.getItem(WINDOW_KEY)
    const n = raw === null || raw === undefined ? NaN : Number(raw)
    return Number.isInteger(n) && n >= 1 && n <= 365 ? n : DEFAULT_WINDOW_DAYS
  } catch {
    return DEFAULT_WINDOW_DAYS
  }
}

export function writeWindowDays(store: Pick<Storage, 'setItem'> | undefined, days: number): void {
  try {
    store?.setItem(WINDOW_KEY, String(days))
  } catch {
    // A storage that refuses keeps the default next time; the page still uses what was chosen for this run.
  }
}
