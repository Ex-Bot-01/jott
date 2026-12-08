// The chat panel's rules, kept out of the component so they can be tested: how a conversation grows as events
// arrive, how an answer is split into text, code and links to notes, and the sentences the panel says.

import type { ApprovalRequest, ChatEvent, ChatFailure, HostAsk, Place } from './ipc'

/** A change the model asked to make, and what the person said. `expired` is a question the answer ended without. */
export interface PendingChange extends ApprovalRequest {
  answer: 'waiting' | 'allowed' | 'declined' | 'expired'
}

export interface ChatEntry {
  id: number
  role: 'user' | 'assistant'
  text: string
  /** What the model did, one line per tool call: "searched “buzzards” · 3 notes". */
  steps: string[]
  /** Sentences about how this answer was made, e.g. that the model could not call tools. */
  notices: string[]
  /** Notes the model read. */
  used: string[]
  /** Notes the model created or changed. */
  changed: string[]
  /** Changes the model asked to make, in order. */
  approvals: PendingChange[]
  /** The tool running right now, and when it started, so the panel can show a clock beside it. */
  working: { text: string; since: number } | null
  /** Since when the model has been thinking without a tool running: the answer's start, or the last step. */
  since: number
  /** A tool ran after the last text, so the model's next words start a new paragraph rather than run on. */
  breakBefore: boolean
  state: 'writing' | 'done' | 'stopped' | 'failed'
  error?: string
}

let nextId = 1

function entry(role: ChatEntry['role'], text: string, state: ChatEntry['state'], now: number): ChatEntry {
  return { id: nextId++, role, text, steps: [], notices: [], used: [], changed: [], approvals: [], working: null, since: now, breakBefore: false, state }
}

export function userEntry(text: string): ChatEntry {
  return entry('user', text, 'done', Date.now())
}

export function answerEntry(now: number = Date.now()): ChatEntry {
  return entry('assistant', '', 'writing', now)
}

/** Applies a streamed event to the answer being written, which is the last entry. Events that arrive when no answer
 *  is being written (a late one after Stop) change nothing. */
export function applyEvent(entries: ChatEntry[], event: ChatEvent, now: number = Date.now()): ChatEntry[] {
  const last = entries[entries.length - 1]
  if (!last || last.role !== 'assistant' || last.state !== 'writing') return entries
  const next: ChatEntry = { ...last }
  switch (event.type) {
    case 'text': {
      const gap = last.breakBefore && last.text.trim() !== '' && event.text.trim() !== '' ? '\n\n' : ''
      next.text = last.text + gap + event.text
      if (event.text.trim() !== '') next.breakBefore = false
      break
    }
    case 'working':
      next.working = { text: event.text, since: now }
      break
    case 'step':
      next.steps = [...last.steps, event.text]
      next.working = null
      next.since = now
      next.breakBefore = true
      break
    case 'approval':
      next.approvals = [...last.approvals, { ...event.text, answer: 'waiting' }]
      break
    case 'changed':
      if (!last.changed.includes(event.text)) next.changed = [...last.changed, event.text]
      break
    default:
      next.notices = [...last.notices, event.text]
  }
  return [...entries.slice(0, -1), next]
}

/** Records the person's answer to a change, wherever in the conversation it is. */
export function answerApproval(entries: ChatEntry[], id: number, allowed: boolean): ChatEntry[] {
  return entries.map((e) =>
    e.approvals.some((a) => a.id === id && a.answer === 'waiting')
      ? { ...e, approvals: e.approvals.map((a) => (a.id === id ? { ...a, answer: allowed ? 'allowed' : 'declined' } : a)) }
      : e,
  )
}

/** Closes the answer being written, with the turn's result or the reason it ended. */
export function finishAnswer(
  entries: ChatEntry[],
  end: { text: string; used: string[]; changed?: string[] } | { failure: ChatFailure },
): ChatEntry[] {
  const last = entries[entries.length - 1]
  if (!last || last.role !== 'assistant' || last.state !== 'writing') return entries
  // A question still open when the answer ended will never be heard; it must not keep offering buttons.
  const approvals = last.approvals.map((a) => (a.answer === 'waiting' ? { ...a, answer: 'expired' as const } : a))
  if ('failure' in end) {
    if (end.failure.kind === 'stopped') return [...entries.slice(0, -1), { ...last, approvals, working: null, state: 'stopped' }]
    return [...entries.slice(0, -1), { ...last, approvals, working: null, state: 'failed', error: failureWords(end.failure) }]
  }
  const changed = [...last.changed, ...(end.changed ?? []).filter((rel) => !last.changed.includes(rel))]
  // The finished text is the authority: a stream event lost on the way must not leave the answer short.
  return [...entries.slice(0, -1), { ...last, text: end.text || last.text, used: end.used, changed, approvals, working: null, state: 'done' }]
}

/** The running tool's line: "searching “owls” · 12 s". Seconds appear only once the wait is long enough to notice. */
export function workingWords(working: { text: string; since: number }, now: number): string {
  const seconds = Math.floor((now - working.since) / 1000)
  return seconds >= 3 ? `${working.text} · ${seconds} s` : `${working.text}…`
}

/** The line while the model thinks between tools: "Thinking · 12 s", so a long pause reads as work, not a hang. */
export function thinkingWords(since: number, now: number): string {
  const seconds = Math.floor((now - since) / 1000)
  return seconds >= 3 ? `Thinking · ${seconds} s` : 'Thinking…'
}

export type Segment =
  | { kind: 'text'; text: string }
  | { kind: 'strong'; text: string }
  | { kind: 'code'; text: string }
  | { kind: 'link'; rel: string; text: string }

/** Splits an answer into plain text, `**bold**`, `code` and links. A code span that names a note in the folder (with
 *  or without its `.md`) becomes a link to it; any other code span stays code, so a path the model invented is not
 *  dressed up as something that can be opened. */
export function segments(text: string, notes: ReadonlySet<string>): Segment[] {
  const out: Segment[] = []
  const pattern = /`([^`\n]+)`|\*\*([^*\n]+)\*\*/g
  let at = 0
  for (const match of text.matchAll(pattern)) {
    const start = match.index ?? 0
    if (start > at) out.push({ kind: 'text', text: text.slice(at, start) })
    if (match[1] !== undefined) {
      const rel = resolveNote(match[1], notes)
      out.push(rel ? { kind: 'link', rel, text: match[1] } : { kind: 'code', text: match[1] })
    } else {
      out.push({ kind: 'strong', text: match[2] })
    }
    at = start + match[0].length
  }
  if (at < text.length) out.push({ kind: 'text', text: text.slice(at) })
  return out
}

/** The note a cited path names, or null. Tolerates a leading `./` or `/` and a missing `.md`. */
export function resolveNote(cited: string, notes: ReadonlySet<string>): string | null {
  const path = cited.trim().replace(/^\.?\//, '').replace(/\\/g, '/')
  if (notes.has(path)) return path
  if (notes.has(`${path}.md`)) return `${path}.md`
  return null
}

export function placeWords(place: Place): string {
  return place === 'thisComputer' ? 'on this computer' : place === 'network' ? 'on your network' : 'on the internet'
}

/** The question before the first message from a folder leaves: where the note text goes. */
export function consentSentence(folder: string, hosts: HostAsk[]): string {
  const where = hosts.map((h) => `${h.host} (${placeWords(h.place)}${h.role === 'rerank' ? ', the ranking server' : ''})`)
  const list = where.length === 1 ? where[0] : `${where.slice(0, -1).join(', ')} and ${where[where.length - 1]}`
  return `Chatting sends your question and the text of notes from ${folder} to ${list}. Allow it for this folder?`
}

/** What the panel says when a turn did not happen. Core's message is already a sentence; a few kinds get a hint about
 *  what to do next as well. */
export function failureWords(failure: ChatFailure): string {
  switch (failure.kind) {
    case 'unauthorized':
      return `${failure.message}. Check the token in Settings → Endpoints.`
    case 'unreachable':
      return `${failure.message}. Is the server running?`
    case 'notConfigured':
      return failure.message
    default:
      return failure.message
  }
}

/** What the approval card's heading says about a change. */
export function approvalHeading(change: ApprovalRequest): string {
  switch (change.action) {
    case 'create':
      return `Create ${change.path}?`
    case 'append':
      return `Add to ${change.path}?`
    case 'edit':
      return `Edit ${change.path}?`
    case 'replace':
      return `Rewrite all of ${change.path}?`
  }
}

export const CHAT_MIN = 300
export const CHAT_DEFAULT = 400
export const CHAT_MAX = 720
export const CHAT_WIDTH_KEY = 'jott.chat.width'

export function clampChatWidth(px: number, viewport: number): number {
  const max = Math.max(CHAT_MIN, Math.min(CHAT_MAX, Math.floor(viewport * 0.5)))
  return Math.round(Math.min(max, Math.max(CHAT_MIN, px)))
}
