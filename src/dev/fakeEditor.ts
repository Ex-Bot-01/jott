// Stand-ins for core's renderer and OKF field commands, for the UI harness (`npm run ui`) and the window's smoke tests.
// They are deliberately small: enough markdown to see the reading view's layout and enough frontmatter to drive the
// OKF panel. The real behaviour is core's, tested there (`render.rs`, `chat/okf_fields.rs`).

import type { FieldEdit, OkfEvent, OkfFields, OkfVerifiedEvent, Rendered } from '../lib/ipc'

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

function parseInlineEvent(raw: string): OkfEvent | null {
  const byMatch = /\bby:\s*(?:"([^"]+)"|'([^']+)'|([^,}\s]+))/.exec(raw)
  const atMatch = /\bat:\s*(?:"([^"]+)"|'([^']+)'|([^,}\s]+))/.exec(raw)
  const by = (byMatch?.[1] ?? byMatch?.[2] ?? byMatch?.[3] ?? '').trim()
  const at = (atMatch?.[1] ?? atMatch?.[2] ?? atMatch?.[3] ?? '').trim()
  return by && at ? { by, at } : null
}

function parseGenerated(text: string): OkfEvent | null {
  const lines = text.replace(/\r\n/g, '\n').split('\n')
  const start = bodyStart(lines)
  if (start === 0) return null
  const frontLines = lines.slice(1, start - 1)
  const idx = frontLines.findIndex((l) => /^generated:/.test(l))
  if (idx < 0) return null
  const inlineVal = frontLines[idx].slice('generated:'.length).trim()
  if (inlineVal) return parseInlineEvent(inlineVal)
  let by = ''
  let at = ''
  for (let i = idx + 1; i < frontLines.length && /^\s/.test(frontLines[i]); i++) {
    const kv = /^\s+(by|at):\s*(.*)$/.exec(frontLines[i])
    if (kv?.[1] === 'by') by = unquote(kv[2]) ?? ''
    if (kv?.[1] === 'at') at = unquote(kv[2]) ?? ''
  }
  return by && at ? { by, at } : null
}

function parseVerifiedRaw(text: string): OkfEvent[] {
  const lines = text.replace(/\r\n/g, '\n').split('\n')
  const start = bodyStart(lines)
  if (start === 0) return []
  const frontLines = lines.slice(1, start - 1)
  const idx = frontLines.findIndex((l) => /^verified:/.test(l))
  if (idx < 0) return []
  const inlineVal = frontLines[idx].slice('verified:'.length).trim()
  if (inlineVal) {
    if (inlineVal.startsWith('[')) {
      const out: OkfEvent[] = []
      for (const m of inlineVal.matchAll(/\{[^}]+\}/g)) {
        const ev = parseInlineEvent(m[0])
        if (ev) out.push(ev)
      }
      return out
    }
    const single = parseInlineEvent(inlineVal)
    return single ? [single] : []
  }
  const out: OkfEvent[] = []
  let cur: { by: string; at: string } | null = null
  const flush = () => {
    if (cur?.by && cur.at) out.push({ by: cur.by, at: cur.at })
    cur = null
  }
  for (let i = idx + 1; i < frontLines.length && /^\s/.test(frontLines[i]); i++) {
    const l = frontLines[i]
    if (/^\s*-\s/.test(l)) {
      flush()
      const inlineEv = parseInlineEvent(l)
      if (inlineEv) {
        out.push(inlineEv)
      } else {
        cur = { by: '', at: '' }
        const kv = /^\s*-\s+(by|at):\s*(.*)$/.exec(l)
        if (kv?.[1] === 'by') cur.by = unquote(kv[2]) ?? ''
        if (kv?.[1] === 'at') cur.at = unquote(kv[2]) ?? ''
      }
    } else if (cur) {
      const kv = /^\s+(by|at):\s*(.*)$/.exec(l)
      if (kv?.[1] === 'by') cur.by = unquote(kv[2]) ?? ''
      if (kv?.[1] === 'at') cur.at = unquote(kv[2]) ?? ''
    }
  }
  flush()
  return out
}

function parseTimeMs(text: string): number | null {
  const ms = Date.parse(text.trim())
  return Number.isNaN(ms) ? null : ms
}

export function fakeOkfFields(text: string): OkfFields {
  const front = parseFront(text)
  const kind = unquote(front?.get('type'))
  const tags = (front?.get('tags') ?? '').replace(/^\[|\]$/g, '').split(',').map((t) => t.trim()).filter(Boolean)
  const generated = parseGenerated(text)
  const changedMs = generated ? parseTimeMs(generated.at) : null
  const verified: OkfVerifiedEvent[] = parseVerifiedRaw(text).map((ev) => {
    if (!generated) return { ...ev, current: true }
    const atMs = parseTimeMs(ev.at)
    return { ...ev, current: changedMs !== null && atMs !== null && atMs >= changedMs }
  })
  const isHuman = (e: OkfVerifiedEvent) => e.by.startsWith('human:')
  const tier = verified.some((e) => e.current && isHuman(e))
    ? 'human-reviewed'
    : verified.some((e) => e.current)
      ? 'machine-confirmed'
      : 'unverified'
  const reviewedBeforeChange = tier !== 'human-reviewed' && verified.some(isHuman)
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
    generated,
    verified,
    tier,
    reviewedBeforeChange,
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

export function fakeMakeConcept(text: string, edits: FieldEdit[], author: string | null, at: string, verified = false): string {
  const clean = author?.trim().replace(/^human:/, '').trim() || ''
  if (verified && !clean) throw { kind: 'malformed', message: 'Say who verified the note: OKF records the person as human:<name>.' }
  const front = edits.map(line).filter((l): l is string => l !== null)
  if (clean) front.push(`generated: { by: "human:${clean}", at: "${at}" }`)
  if (verified && clean) front.push(`verified: { by: "human:${clean}", at: "${at}" }`)
  return `---\n${front.join('\n')}\n---\n\n${text}`
}

export function fakeVerify(text: string, reviewer: string, at: string): string {
  const clean = reviewer.trim().replace(/^human:/, '').trim()
  const event = `{ by: "human:${clean}", at: "${at}" }`
  const lines = text.replace(/\r\n/g, '\n').split('\n')
  const end = lines.indexOf('---', 1)
  if (lines[0] !== '---' || end < 0) throw { kind: 'malformed', message: 'This note has no frontmatter yet.' }
  const front = lines.slice(1, end)
  const idx = front.findIndex((l) => /^verified:/.test(l))
  if (idx < 0) {
    front.push(`verified: ${event}`)
  } else {
    const inlineVal = front[idx].slice('verified:'.length).trim()
    if (inlineVal.startsWith('{')) {
      front.splice(idx, 1, 'verified:', `  - ${inlineVal}`, `  - ${event}`)
    } else if (inlineVal.startsWith('[') && inlineVal.endsWith(']')) {
      const inner = inlineVal.slice(1, -1).trim()
      front[idx] = `verified: [${inner ? `${inner}, ` : ''}${event}]`
    } else {
      let last = idx
      while (last + 1 < front.length && /^\s/.test(front[last + 1])) last++
      front.splice(last + 1, 0, `  - ${event}`)
    }
  }
  return ['---', ...front, '---', ...lines.slice(end + 1)].join('\n')
}

export function fakeStampGenerated(text: string, author: string, at: string): string {
  const stamp = `generated: { by: "human:${author.replace(/^human:/, '')}", at: "${at}" }`
  return /\ngenerated:.*\n/.test(text) ? text.replace(/\ngenerated:.*\n/, `\n${stamp}\n`) : text.replace(/\n---\n/, `\n${stamp}\n---\n`)
}
