/**
 * The palette's decisions: what was typed (a search or a command), which notes match by name, and which commands
 * exist right now. `Palette.svelte` only draws what these answer.
 *
 * Name matching runs on the tree listing the window already holds, so jumping to a note never waits on np and works
 * without it. Searching inside notes is np's job and stays in `searchState.ts`.
 */

import type { ImageCatalogEntry, NodeEntry, TagEntry } from './ipc'
import type { ViewMode } from './editorMode'

export type PaletteMode = 'search' | 'commands'
export type SearchScope = 'all' | 'notes' | 'images' | 'tags'

/** A leading `>` means commands, as in every editor that has a palette. */
export function parseQuery(raw: string): { mode: PaletteMode; text: string } {
  const trimmed = raw.trimStart()
  if (trimmed.startsWith('>')) return { mode: 'commands', text: trimmed.slice(1).trim() }
  return { mode: 'search', text: raw.trim() }
}

/** How a note is named on screen: its file name without `.md`. Other suffixes stay, so a `.txt` or a `.png` is still
 *  visibly not a note. */
export function displayName(rel: string): string {
  const base = rel.slice(rel.lastIndexOf('/') + 1)
  return /\.md$/i.test(base) ? base.slice(0, -3) : base
}

/** The folder part of a path, without its trailing slash; empty at the vault root. */
export function folderOf(rel: string): string {
  const cut = rel.lastIndexOf('/')
  return cut < 0 ? '' : rel.slice(0, cut)
}

export interface NameHit {
  rel: string
  name: string
  folder: string
}

/** Notes whose name matches every word typed. A name that starts with the first word ranks first, then a word inside
 *  the name that starts with it, then a match anywhere in the path; ties go to the most recently changed note. */
export function matchNames(nodes: NodeEntry[], query: string, limit = 6): NameHit[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return []
  const scored: { hit: NameHit; rank: number; mtime: number }[] = []
  for (const node of nodes) {
    if (node.kind !== 'Note' && node.kind !== 'Generated') continue
    const name = displayName(node.rel)
    const lowerName = name.toLowerCase()
    const lowerPath = node.rel.toLowerCase()
    if (!words.every((word) => lowerPath.includes(word))) continue
    const first = words[0]
    const rank = lowerName.startsWith(first)
      ? 0
      : lowerName.split(/[\s\-_.]+/).some((part) => part.startsWith(first))
        ? 1
        : lowerName.includes(first)
          ? 2
          : 3
    scored.push({ hit: { rel: node.rel, name, folder: folderOf(node.rel) }, rank, mtime: node.mtimeMs ?? 0 })
  }
  scored.sort((a, b) => a.rank - b.rank || b.mtime - a.mtime || a.hit.rel.localeCompare(b.hit.rel))
  return scored.slice(0, limit).map((entry) => entry.hit)
}

/** Parse optional `image:` or `#tag` prefix inside a search query. */
export function parseSearchPrefix(text: string): { impliedScope: SearchScope | null; cleanQuery: string } {
  const trimmed = text.trim()
  if (/^images?:/i.test(trimmed)) {
    return { impliedScope: 'images', cleanQuery: trimmed.replace(/^images?:\s*/i, '') }
  }
  if (trimmed.startsWith('#') && !trimmed.includes(' ')) {
    return { impliedScope: 'tags', cleanQuery: trimmed.slice(1) }
  }
  return { impliedScope: null, cleanQuery: trimmed }
}

export interface ImageMatch {
  rel: string
  name: string
  folder: string
  altTexts: string[]
  linkedNotes: string[]
}

/** Match vault images by filename, folder, or `![alt]` captions written in notes. */
export function matchImages(
  catalog: ImageCatalogEntry[],
  nodes: NodeEntry[],
  query: string,
  limit = 12,
): ImageMatch[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  const byRel = new Map<string, ImageCatalogEntry>()
  for (const item of catalog) byRel.set(item.rel, item)
  for (const node of nodes) {
    if (node.kind === 'Image' && !byRel.has(node.rel)) {
      byRel.set(node.rel, {
        rel: node.rel,
        name: node.rel.slice(node.rel.lastIndexOf('/') + 1),
        size: node.size,
        mtimeMs: node.mtimeMs,
        altTexts: [],
        linkedNotes: [],
      })
    }
  }
  const entries = [...byRel.values()]
  if (words.length === 0) {
    return entries
      .sort((a, b) => (b.mtimeMs ?? 0) - (a.mtimeMs ?? 0) || a.rel.localeCompare(b.rel))
      .slice(0, limit)
      .map((e) => ({
        rel: e.rel,
        name: e.name,
        folder: folderOf(e.rel),
        altTexts: e.altTexts,
        linkedNotes: e.linkedNotes,
      }))
  }
  const scored: { item: ImageMatch; rank: number; mtime: number }[] = []
  for (const e of entries) {
    const lowerName = e.name.toLowerCase()
    const lowerRel = e.rel.toLowerCase()
    const lowerAlt = e.altTexts.join(' ').toLowerCase()
    const combined = `${lowerRel} ${lowerAlt}`
    if (!words.every((w) => combined.includes(w))) continue
    const first = words[0]
    const rank = lowerName.startsWith(first) ? 0 : lowerName.includes(first) ? 1 : lowerAlt.includes(first) ? 2 : 3
    scored.push({
      item: {
        rel: e.rel,
        name: e.name,
        folder: folderOf(e.rel),
        altTexts: e.altTexts,
        linkedNotes: e.linkedNotes,
      },
      rank,
      mtime: e.mtimeMs ?? 0,
    })
  }
  scored.sort((a, b) => a.rank - b.rank || b.mtime - a.mtime || a.item.rel.localeCompare(b.item.rel))
  return scored.slice(0, limit).map((s) => s.item)
}

/** Match `#tags` extracted across frontmatter and prose. */
export function matchTags(tags: TagEntry[], query: string, limit = 16): TagEntry[] {
  const clean = query.trim().replace(/^#+/, '').toLowerCase()
  if (!clean) return tags.slice(0, limit)
  return tags
    .filter((t) => t.tag.includes(clean))
    .sort((a, b) => Number(b.tag.startsWith(clean)) - Number(a.tag.startsWith(clean)) || b.count - a.count || a.tag.localeCompare(b.tag))
    .slice(0, limit)
}

export type CommandId =
  | 'new-note'
  | 'new-folder'
  | 'today'
  | 'find'
  | 'reveal'
  | 'pin'
  | 'rename'
  | 'move'
  | 'delete'
  | 'close'
  | 'versions'
  | 'toggle-sidebar'
  | 'chat'
  | 'open-folder'
  | 'settings'
  | 'about'
  | 'diagnostics'
  | 'index-now'
  | 'allow-embeddings'
  | `view:${ViewMode}`
  | 'toggle-toolbar'
  | 'make-okf'
  | 'okf-restructure'
  | 'okf-cluster'
  | 'okf-import'
  | 'okf-bundle'
  | 'toggle-archived'
  | `recent:${string}`

export interface Command {
  id: CommandId
  label: string
  /** The shortcut, written the way the palette shows it. */
  keys?: string
}

export interface CommandFacts {
  vaultOpen: boolean
  /** A note is open and it is the person's own, not np's catalogue. */
  noteEditable: boolean
  noteOpen: boolean
  versionsOn: boolean
  /** np could embed if asked: an offer or a consent question is on the table. */
  canAllowEmbeddings: boolean
  /** Folders the registry remembers, the open one excluded. */
  recents: { path: string; name: string }[]
  /** How the open note is shown, for the view commands; absent where nothing is open. */
  view?: { mode: ViewMode; toolbar: boolean }
  archivedCount?: number
  showArchived?: boolean
}

const VIEW_COMMANDS: { mode: ViewMode; label: string; keys?: string }[] = [
  { mode: 'live', label: 'Live preview: markers hidden except where you type' },
  { mode: 'styled', label: 'Styled markdown: markers faded' },
  { mode: 'source', label: 'Source: the raw markdown' },
  { mode: 'split', label: 'Split view: source beside the rendered note' },
  { mode: 'reading', label: 'Reading view', keys: 'Ctrl Shift E' },
]

/** Every command that can run right now, in the order the palette lists them before anything is typed. A command that
 *  would only be refused is left out rather than shown disabled: the palette is a list of things to do. */
export function commandList(facts: CommandFacts): Command[] {
  const list: Command[] = []
  if (facts.vaultOpen) {
    list.push({ id: 'new-note', label: 'New note', keys: 'Ctrl N' })
    list.push({ id: 'new-folder', label: 'New folder', keys: 'Ctrl Shift N' })
    list.push({ id: 'today', label: 'Today’s tasks and daily note', keys: 'Ctrl Shift T' })
  }
  if (facts.noteOpen) {
    list.push({ id: 'find', label: 'Find in note…', keys: 'Ctrl F' })
    list.push({ id: 'pin', label: 'Pin note beside editor' })
    list.push({ id: 'reveal', label: 'Show in folder' })
  }
  if (facts.noteEditable) {
    list.push({ id: 'rename', label: 'Rename note…', keys: 'F2' })
    list.push({ id: 'move', label: 'Move note to…' })
    list.push({ id: 'delete', label: 'Move note to trash', keys: 'Delete' })
    if (facts.versionsOn) list.push({ id: 'versions', label: 'Show earlier versions…' })
  }
  if (facts.noteOpen) list.push({ id: 'close', label: 'Close note', keys: 'Ctrl W' })
  if (facts.noteOpen && facts.view) {
    for (const view of VIEW_COMMANDS) {
      if (view.mode !== facts.view.mode) list.push({ id: `view:${view.mode}`, label: view.label, keys: view.keys })
    }
    list.push({ id: 'toggle-toolbar', label: facts.view.toolbar ? 'Hide the formatting toolbar' : 'Show the formatting toolbar' })
  }
  if (facts.noteEditable) {
    list.push({ id: 'make-okf', label: 'OKF fields of this note…' })
    list.push({ id: 'okf-restructure', label: 'Restructure this note as OKF with AI…' })
  }
  if (facts.vaultOpen) {
    list.push({ id: 'okf-cluster', label: 'Cluster loose notes into OKF bundle…' })
    list.push({ id: 'okf-import', label: 'Import as OKF…' })
    list.push({ id: 'okf-bundle', label: 'OKF bundle…' })
    if ((facts.archivedCount ?? 0) > 0 || facts.showArchived) {
      list.push({
        id: 'toggle-archived',
        label: facts.showArchived
          ? 'Hide archived OKF originals in sidebar'
          : `Show archived OKF originals in sidebar (${facts.archivedCount ?? 0})`,
      })
    }
  }
  if (facts.vaultOpen) list.push({ id: 'chat', label: 'Ask your notes', keys: 'Ctrl L' })
  list.push({ id: 'toggle-sidebar', label: 'Show or hide the sidebar', keys: 'Ctrl \\' })
  if (facts.vaultOpen) list.push({ id: 'index-now', label: 'Index now' })
  if (facts.canAllowEmbeddings) list.push({ id: 'allow-embeddings', label: 'Download the embedding model…' })
  list.push({ id: 'open-folder', label: 'Open folder…' })
  for (const recent of facts.recents) list.push({ id: `recent:${recent.path}`, label: `Open recent: ${recent.name}` })
  list.push({ id: 'settings', label: 'Settings', keys: 'Ctrl ,' })
  list.push({ id: 'about', label: 'About Jott' })
  list.push({ id: 'diagnostics', label: 'Diagnostics', keys: 'Ctrl Shift D' })
  return list
}

/** Commands whose label holds every word typed, in list order. */
export function filterCommands(commands: Command[], text: string): Command[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return commands
  return commands.filter((command) => {
    const label = command.label.toLowerCase()
    return words.every((word) => label.includes(word))
  })
}

/** Up and Down wrap around, so the last row is one key away from the first. */
export function stepSelection(current: number, delta: number, count: number): number {
  if (count <= 0) return 0
  return (((current + delta) % count) + count) % count
}
