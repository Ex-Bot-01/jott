/**
 * The notes opened most recently in a folder, newest first — what the empty pane offers. Kept by the window in local
 * storage, one list per folder, so nothing is written into the vault.
 */

type Store = Pick<Storage, 'getItem' | 'setItem'> | null

export const RECENT_MAX = 8
const KEY = 'jott.recent:'

export function loadRecent(store: Store, vault: string): string[] {
  if (!store) return []
  try {
    const parsed: unknown = JSON.parse(store.getItem(KEY + vault) ?? '[]')
    return Array.isArray(parsed) ? parsed.filter((rel): rel is string => typeof rel === 'string').slice(0, RECENT_MAX) : []
  } catch {
    return []
  }
}

/** `rel` moves to the front; the list keeps at most `RECENT_MAX`. */
export function pushRecent(list: string[], rel: string): string[] {
  return [rel, ...list.filter((entry) => entry !== rel)].slice(0, RECENT_MAX)
}

/** A rename or a move keeps the note's place in the list. */
export function renameRecent(list: string[], from: string, to: string): string[] {
  return list.map((entry) => (entry === from ? to : entry))
}

export function saveRecent(store: Store, vault: string, list: string[]): void {
  try {
    store?.setItem(KEY + vault, JSON.stringify(list))
  } catch {
    // No storage, or it is full: the list lasts this run.
  }
}

/** When a note was last changed, said the short way: "just now", "5 min ago", "yesterday", "Mon", "28 Nov". */
export function whenChanged(mtimeMs: number | null, now: number): string {
  if (mtimeMs === null) return ''
  const seconds = Math.max(0, Math.round((now - mtimeMs) / 1000))
  if (seconds < 60) return 'just now'
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`
  const then = new Date(mtimeMs)
  const today = new Date(now)
  const startOfToday = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime()
  if (mtimeMs >= startOfToday) return then.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  if (mtimeMs >= startOfToday - 86_400_000) return 'yesterday'
  if (mtimeMs >= startOfToday - 6 * 86_400_000) return then.toLocaleDateString(undefined, { weekday: 'short' })
  return then.toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
}
