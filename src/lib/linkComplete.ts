// Completing a link to another note while typing (NOTES.md decision 6, issue #34).
//
// Two places a link is being written open the list: `[[` (the habit people bring from other note apps) and `](`
// after link text. Either way what lands in the file is a standard markdown link with a path relative to the note
// being written, which is the form note-processor resolves and every other markdown tool reads. `[[…]]` itself is
// never written.
//
// Pure: text and the folder's listing in, ranges and options out. The CodeMirror wiring is in `Editor.svelte`.

import type { NodeEntry } from './ipc'

export interface LinkContext {
  /** `wiki`: `[[query`, replaced whole by `[Name](path)`. `md`: `](query`, where only `query` becomes the path. */
  kind: 'wiki' | 'md'
  /** Offset in the line where the replaced text starts. */
  from: number
  query: string
}

/** What is being typed at the end of `before` (the line up to the caret), if it is a link. */
export function linkContext(before: string): LinkContext | null {
  const wiki = /\[\[([^[\]\n]*)$/.exec(before)
  if (wiki) return { kind: 'wiki', from: wiki.index, query: wiki[1] }
  const md = /\]\(([^()\s<>]*)$/.exec(before)
  if (md) return { kind: 'md', from: md.index + 2, query: md[1] }
  return null
}

export interface LinkTarget {
  rel: string
  /** The file name without `.md`, which is what a person types to find it. */
  name: string
  /** The folder, shown when it tells two notes of the same name apart. */
  folder: string
}

function nameOf(rel: string): string {
  return rel.split('/').pop()!.replace(/\.md$/i, '')
}

function folderOf(rel: string): string {
  const cut = rel.lastIndexOf('/')
  return cut < 0 ? '' : rel.slice(0, cut)
}

/** The notes worth offering for `query`: names that start with it first, then names that contain it, then paths
 *  that contain it; most recently changed first within each. The note being written is left out. */
export function linkTargets(nodes: NodeEntry[], current: string | null, query: string, limit = 50): LinkTarget[] {
  const q = query.trim().toLowerCase()
  const scored: { target: LinkTarget; rank: number; mtime: number }[] = []
  for (const node of nodes) {
    if (node.kind !== 'Note' || node.rel === current) continue
    const name = nameOf(node.rel)
    const lower = name.toLowerCase()
    const rank = q === '' ? 0 : lower.startsWith(q) ? 0 : lower.includes(q) ? 1 : node.rel.toLowerCase().includes(q) ? 2 : -1
    if (rank < 0) continue
    scored.push({ target: { rel: node.rel, name, folder: folderOf(node.rel) }, rank, mtime: node.mtimeMs ?? 0 })
  }
  scored.sort((a, b) => a.rank - b.rank || b.mtime - a.mtime || (a.target.rel < b.target.rel ? -1 : 1))
  return scored.slice(0, limit).map((s) => s.target)
}

/** `to` as seen from the note at `from`: `../kestrel.md` from `daily/x.md`. */
export function relativePath(from: string | null, to: string): string {
  const fromDirs = from === null ? [] : from.split('/').slice(0, -1)
  const toParts = to.split('/')
  let shared = 0
  while (shared < fromDirs.length && shared < toParts.length - 1 && fromDirs[shared] === toParts[shared]) shared++
  return [...fromDirs.slice(shared).map(() => '..'), ...toParts.slice(shared)].join('/')
}

/** A link destination as markdown needs it written: in `<…>` when it has a space or a bracket, because
 *  note-processor resolves `<a b.md>` but does not decode `a%20b.md`. */
export function destination(path: string): string {
  return /[\s()]/.test(path) ? `<${path}>` : path
}

/** The text that replaces the typed context when `target` is chosen. */
export function linkInsert(kind: LinkContext['kind'], from: string | null, target: LinkTarget): string {
  const dest = destination(relativePath(from, target.rel))
  return kind === 'wiki' ? `[${target.name}](${dest})` : dest
}
