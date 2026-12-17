// Where a link in the rendered note goes. Core hands the preview links as written; the window decides what a click
// means: another note opens in Jott, a web or mail address opens outside, a footnote scrolls, and anything that would
// leave the folder or use another scheme does nothing.

import type { NodeEntry } from './ipc'

export type LinkGoal =
  | { kind: 'note'; rel: string }
  | { kind: 'external'; url: string }
  | { kind: 'anchor'; id: string }
  | { kind: 'none' }

const SCHEME = /^[a-z][a-z0-9+.-]*:/i

function decode(text: string): string {
  try {
    return decodeURIComponent(text)
  } catch {
    return text
  }
}

/** A path inside the folder with `.` and `..` worked out, or `null` when it climbs out of it. */
export function normalise(parts: string[]): string | null {
  const out: string[] = []
  for (const part of parts) {
    if (part === '' || part === '.') continue
    if (part === '..') {
      if (out.length === 0) return null
      out.pop()
    } else out.push(part)
  }
  return out.length === 0 ? null : out.join('/')
}

/** A standard link's destination, as OKF resolves it (v0.3 §6): a scheme is an address, `/` starts at the top of the
 *  folder, anything else is relative to the note it is written in. */
export function linkGoal(href: string, fromRel: string): LinkGoal {
  const raw = href.trim().replace(/^<(.*)>$/, '$1')
  if (raw === '') return { kind: 'none' }
  if (raw.startsWith('#')) return raw.length > 1 ? { kind: 'anchor', id: decode(raw.slice(1)) } : { kind: 'none' }
  if (SCHEME.test(raw)) return /^(https?|mailto):/i.test(raw) ? { kind: 'external', url: raw } : { kind: 'none' }
  const path = decode(raw.split(/[?#]/)[0])
  const base = path.startsWith('/') ? [] : fromRel.split('/').slice(0, -1)
  const rel = normalise([...base, ...path.split('/')])
  return rel === null ? { kind: 'none' } : { kind: 'note', rel }
}

/** The note a `[[wikilink]]` names: an exact path first, then the one note of that name, preferring the linking note's
 *  own folder. `null` when there is none, or several and none is closer. */
export function wikilinkGoal(target: string, nodes: NodeEntry[], fromRel: string): string | null {
  const name = target.split('#')[0].trim()
  if (name === '') return null
  const files = nodes.filter((n) => n.kind !== 'Folder').map((n) => n.rel)
  const lower = (s: string) => s.toLowerCase()
  const withExt = /\.[a-z0-9]{1,5}$/i.test(name) ? name : `${name}.md`
  const exact = files.find((rel) => lower(rel) === lower(withExt))
  if (exact) return exact
  const matches = files.filter((rel) => lower(rel.split('/').pop() ?? '') === lower(withExt.split('/').pop() ?? '') && lower(rel).endsWith(lower(withExt)))
  if (matches.length === 1) return matches[0]
  const folder = fromRel.split('/').slice(0, -1).join('/')
  const near = matches.filter((rel) => rel.split('/').slice(0, -1).join('/') === folder)
  return near.length === 1 ? near[0] : null
}
