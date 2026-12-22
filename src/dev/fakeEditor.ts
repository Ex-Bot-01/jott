// Stand-ins for core's renderer and OKF field commands, for the UI harness (`npm run ui`) and the window's smoke tests.
// They are deliberately small: enough markdown to see the reading view's layout and enough frontmatter to drive the
// OKF panel. The real behaviour is core's, tested there (`render.rs`, `chat/okf_fields.rs`).

import type { FieldEdit, OkfFields, Rendered } from '../lib/ipc'

const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

function inline(text: string): string {
  return escape(text)
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/_([^_]+)_/g, '<em>$1</em>')
    .replace(/`([^`]+)`/g, '<code>$1</code>')
    .replace(/~~([^~]+)~~/g, '<del>$1</del>')
    .replace(/\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (_, target: string, label?: string) => `<a class="wikilink" href="#" data-wikilink="${target}">${label ?? target}</a>`)
    .replace(/!\[([^\]]*)\]\(([^)]*)\)/g, '<a class="image" href="$2">$1</a>')
    .replace(/\[([^\]]+)\]\(([^)]*)\)/g, '<a href="$2">$1</a>')
}

function bodyStart(lines: string[]): number {
  if (lines[0] !== '---') return 0
  const end = lines.indexOf('---', 1)
  return end < 0 ? 0 : end + 1
}

export function fakeRender(text: string): Rendered {
  const lines = text.replace(/\r\n/g, '\n').split('\n')
  const out: string[] = []
  let i = bodyStart(lines)
  while (i < lines.length) {
    const line = lines[i]
    const n = i + 1
    if (line.trim() === '') {
      i++
      continue
    }
    const heading = /^(#{1,6})\s+(.*)$/.exec(line)
    if (heading) {
      out.push(`<div class="blk" data-line="${n}"><h${heading[1].length}>${inline(heading[2])}</h${heading[1].length}></div>`)
      i++
      continue
    }
    if (/^\s*([-*+]|\d+[.)])\s/.test(line)) {
      const ordered = /^\s*\d/.test(line)
      const items: string[] = []
      while (i < lines.length && /^\s*([-*+]|\d+[.)])\s/.test(lines[i])) {
        const item = lines[i].replace(/^\s*([-*+]|\d+[.)])\s+/, '')
        const task = /^\[([ xX])\]\s+(.*)$/.exec(item)
        items.push(
          task
            ? `<li><span class="task-box" role="checkbox" aria-checked="${task[1] !== ' '}" data-line="${i + 1}"></span>${inline(task[2])}</li>`
            : `<li>${inline(item)}</li>`,
        )
        i++
      }
      const tag = ordered ? 'ol' : 'ul'
      out.push(`<div class="blk" data-line="${n}"><${tag}>${items.join('')}</${tag}></div>`)
      continue
    }
    if (line.startsWith('|')) {
      const rows: string[][] = []
      while (i < lines.length && lines[i].startsWith('|')) {
        if (!/^\|\s*-/.test(lines[i])) rows.push(lines[i].split('|').slice(1, -1).map((c) => c.trim()))
        i++
      }
      const [head, ...body] = rows
      out.push(
        `<div class="blk" data-line="${n}"><table><thead><tr>${head.map((c) => `<th>${inline(c)}</th>`).join('')}</tr></thead><tbody>${body
          .map((r) => `<tr>${r.map((c) => `<td>${inline(c)}</td>`).join('')}</tr>`)
          .join('')}</tbody></table></div>`,
      )
      continue
    }
    if (line.startsWith('>')) {
      const quoted: string[] = []
      while (i < lines.length && lines[i].startsWith('>')) quoted.push(lines[i++].replace(/^>\s?/, ''))
      out.push(`<div class="blk" data-line="${n}"><blockquote><p>${inline(quoted.join(' '))}</p></blockquote></div>`)
      continue
    }
    if (line.startsWith('```')) {
      const code: string[] = []
      i++
      while (i < lines.length && !lines[i].startsWith('```')) code.push(lines[i++])
      i++
      out.push(`<div class="blk" data-line="${n}"><pre><code>${escape(code.join('\n'))}</code></pre></div>`)
      continue
    }
    if (/^(-{3,}|\*{3,})$/.test(line.trim())) {
      out.push(`<div class="blk" data-line="${n}"><hr></div>`)
      i++
      continue
    }
    const para: string[] = []
    while (i < lines.length && lines[i].trim() !== '' && !/^(#|>|```|\||\s*[-*+]\s)/.test(lines[i])) para.push(lines[i++])
    out.push(`<div class="blk" data-line="${n}"><p>${inline(para.join(' '))}</p></div>`)
  }
  return { html: out.join('\n') }
}

/** The frontmatter's `key: value` lines, flow lists split. Good enough for what the harness writes. */
function parseFront(text: string): Map<string, string> | null {
  const lines = text.replace(/\r\n/g, '\n').split('\n')
  const start = bodyStart(lines)
  if (start === 0) return null
  const map = new Map<string, string>()
  for (const line of lines.slice(1, start - 1)) {
    const kv = /^([A-Za-z_][\w-]*):\s*(.*)$/.exec(line)
    if (kv) map.set(kv[1], kv[2])
  }
  return map
}

const unquote = (v: string | undefined) => {
  const t = (v ?? '').trim()
  return t === '' ? null : t.replace(/^"(.*)"$/, '$1')
}

function parseSources(text: string): OkfFields['sources'] {
  const lines = text.replace(/\r\n/g, '\n').split('\n')
  const start = bodyStart(lines)
  if (start === 0) return []
  const frontLines = lines.slice(1, start - 1)
  const out: OkfFields['sources'] = []
  let i = frontLines.findIndex((l) => /^sources:\s*$/.test(l))
  if (i < 0) return []
  i += 1
  let cur: { id: string | null; title: string | null; resource: string | null } | null = null
  const flush = () => {
    if (cur?.resource) out.push({ id: cur.id, title: cur.title, resource: cur.resource })
    cur = null
  }
  for (; i < frontLines.length; i++) {
    const l = frontLines[i]
    if (!/^\s/.test(l)) break
    if (/^\s*-\s/.test(l)) {
      flush()
      cur = { id: null, title: null, resource: null }
      const kv = /^\s*-\s+([A-Za-z_][\w-]*):\s*(.*)$/.exec(l)
      if (kv && (kv[1] === 'id' || kv[1] === 'title' || kv[1] === 'resource')) cur[kv[1]] = unquote(kv[2])
    } else if (cur) {
      const kv = /^\s+([A-Za-z_][\w-]*):\s*(.*)$/.exec(l)
      if (kv && (kv[1] === 'id' || kv[1] === 'title' || kv[1] === 'resource')) cur[kv[1]] = unquote(kv[2])
    }
  }
  flush()
  return out
}

export function fakeOkfFields(text: string): OkfFields {
  const front = parseFront(text)
  const kind = unquote(front?.get('type'))
  const tags = (front?.get('tags') ?? '').replace(/^\[|\]$/g, '').split(',').map((t) => t.trim()).filter(Boolean)
  const verified = /human:/.test(front?.get('verified') ?? '')
  return {
    frontmatter: front !== null,
    concept: kind !== null,
    type: kind,
    title: unquote(front?.get('title')),
    description: unquote(front?.get('description')),
    tags,
    status: unquote(front?.get('status')),
    resource: unquote(front?.get('resource')),
    staleAfter: unquote(front?.get('stale_after')),
    sources: parseSources(text),
    generated: null,
    verified: [],
    tier: verified ? 'human-reviewed' : 'unverified',
    reviewedBeforeChange: false,
    stale: false,
    otherKeys: [...(front?.keys() ?? [])].filter((k) => !['type', 'title', 'description', 'tags', 'status', 'resource', 'stale_after', 'generated', 'verified'].includes(k)),
    check: { errors: front !== null && kind === null ? ['The frontmatter has no `type`.'] : [], warnings: [] },
  }
}

function line(edit: FieldEdit): string | null {
  if (edit.value === null || (Array.isArray(edit.value) ? edit.value.length === 0 : edit.value.trim() === '')) return null
  return `${edit.key}: ${Array.isArray(edit.value) ? `[${edit.value.join(', ')}]` : /[:#]/.test(edit.value) ? `"${edit.value}"` : edit.value}`
}

export function fakeSetFields(text: string, edits: FieldEdit[]): string {
  const lines = text.split('\n')
  const end = lines.indexOf('---', 1)
  if (lines[0] !== '---' || end < 0) throw { kind: 'malformed', message: 'This note has no frontmatter yet.' }
  let front = lines.slice(1, end)
  for (const edit of edits) {
    const next = line(edit)
    const at = front.findIndex((l) => l.startsWith(`${edit.key}:`))
    if (at >= 0) front = next === null ? front.filter((_, i) => i !== at) : front.map((l, i) => (i === at ? next : l))
    else if (next !== null) front.push(next)
  }
  return ['---', ...front, '---', ...lines.slice(end + 1)].join('\n')
}

export function fakeMakeConcept(text: string, edits: FieldEdit[], author: string | null, at: string): string {
  const front = edits.map(line).filter((l): l is string => l !== null)
  if (author) front.push(`generated: { by: "human:${author.replace(/^human:/, '')}", at: "${at}" }`)
  return `---\n${front.join('\n')}\n---\n\n${text}`
}

export function fakeStampGenerated(text: string, author: string, at: string): string {
  const stamp = `generated: { by: "human:${author.replace(/^human:/, '')}", at: "${at}" }`
  return /\ngenerated:.*\n/.test(text) ? text.replace(/\ngenerated:.*\n/, `\n${stamp}\n`) : text.replace(/\n---\n/, `\n${stamp}\n---\n`)
}
