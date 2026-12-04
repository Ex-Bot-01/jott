import { describe, expect, it } from 'vitest'
import {
  answerEntry,
  applyEvent,
  clampChatWidth,
  consentSentence,
  failureWords,
  finishAnswer,
  resolveNote,
  segments,
  userEntry,
  workingWords,
  CHAT_MIN,
} from './chat'

const notes = new Set(['kestrel.md', 'field-log/2026-11-14.md', 'scratch.txt'])

describe('a conversation as events arrive', () => {
  it('streams text, steps and notices into the answer being written', () => {
    let entries = [userEntry('Buzzards?'), answerEntry()]
    entries = applyEvent(entries, { type: 'step', text: 'searched “buzzards” · 1 note' })
    entries = applyEvent(entries, { type: 'text', text: 'Two ' })
    entries = applyEvent(entries, { type: 'text', text: 'buzzards.' })
    entries = applyEvent(entries, { type: 'notice', text: 'no tools' })
    const answer = entries[1]
    expect(answer.text).toBe('Two buzzards.')
    expect(answer.steps).toEqual(['searched “buzzards” · 1 note'])
    expect(answer.notices).toEqual(['no tools'])
    expect(entries[0].text).toBe('Buzzards?')
  })

  it('shows the running tool until its step arrives, and drops it when the answer ends', () => {
    let entries = [userEntry('q'), answerEntry()]
    entries = applyEvent(entries, { type: 'working', text: 'searching “owls”' }, 1_000)
    expect(entries[1].working).toEqual({ text: 'searching “owls”', since: 1_000 })
    expect(workingWords(entries[1].working!, 1_500)).toBe('searching “owls”…')
    expect(workingWords(entries[1].working!, 13_200)).toBe('searching “owls” · 12 s')
    entries = applyEvent(entries, { type: 'step', text: 'searched “owls” · 2 notes' })
    expect(entries[1].working).toBeNull()
    entries = applyEvent(entries, { type: 'working', text: 'reading a.md' })
    entries = finishAnswer(entries, { failure: { kind: 'stopped', message: 'Stopped.' } })
    expect(entries[1].working).toBeNull()
  })

  it('ignores an event that arrives after the answer ended', () => {
    let entries = [userEntry('q'), answerEntry()]
    entries = finishAnswer(entries, { failure: { kind: 'stopped', message: 'Stopped.' } })
    expect(entries[1].state).toBe('stopped')
    expect(applyEvent(entries, { type: 'text', text: 'late' })).toBe(entries)
  })

  it('takes the finished text over the streamed one, and records what was read', () => {
    let entries = [userEntry('q'), answerEntry()]
    entries = applyEvent(entries, { type: 'text', text: 'Two buz' })
    entries = finishAnswer(entries, { text: 'Two buzzards.', used: ['field-log/2026-11-14.md'] })
    expect(entries[1]).toMatchObject({ text: 'Two buzzards.', used: ['field-log/2026-11-14.md'], state: 'done' })
  })

  it('keeps what was written when a turn fails, and says why', () => {
    let entries = [userEntry('q'), answerEntry()]
    entries = applyEvent(entries, { type: 'text', text: 'Partial' })
    entries = finishAnswer(entries, { failure: { kind: 'unauthorized', message: 'The server refused the token' } })
    expect(entries[1]).toMatchObject({ text: 'Partial', state: 'failed', error: 'The server refused the token. Check the token in Settings → Chat.' })
  })
})

describe('an answer split for display', () => {
  it('links cited notes that exist and leaves other code as code', () => {
    expect(segments('See `field-log/2026-11-14` and `kestrel.md`, not `owls.md` or `ls -la`.', notes)).toEqual([
      { kind: 'text', text: 'See ' },
      { kind: 'link', rel: 'field-log/2026-11-14.md', text: 'field-log/2026-11-14' },
      { kind: 'text', text: ' and ' },
      { kind: 'link', rel: 'kestrel.md', text: 'kestrel.md' },
      { kind: 'text', text: ', not ' },
      { kind: 'code', text: 'owls.md' },
      { kind: 'text', text: ' or ' },
      { kind: 'code', text: 'ls -la' },
      { kind: 'text', text: '.' },
    ])
  })

  it('marks bold and keeps everything else as text', () => {
    expect(segments('**Two** buzzards', notes)).toEqual([
      { kind: 'strong', text: 'Two' },
      { kind: 'text', text: ' buzzards' },
    ])
    expect(segments('plain', notes)).toEqual([{ kind: 'text', text: 'plain' }])
    expect(segments('', notes)).toEqual([])
  })

  it('accepts the ways a model writes a path', () => {
    expect(resolveNote('./kestrel', notes)).toBe('kestrel.md')
    expect(resolveNote('/field-log/2026-11-14.md', notes)).toBe('field-log/2026-11-14.md')
    expect(resolveNote('field-log\\2026-11-14.md', notes)).toBe('field-log/2026-11-14.md')
    expect(resolveNote('scratch.txt', notes)).toBe('scratch.txt')
    expect(resolveNote('scratch', notes)).toBeNull()
  })
})

describe('what the panel says', () => {
  it('names every server and where it is before note text leaves', () => {
    expect(consentSentence('Birds', [{ host: 'localhost:1234', place: 'thisComputer', role: 'chat' }])).toBe(
      'Chatting sends your question and the text of notes from Birds to localhost:1234 (on this computer). Allow it for this folder?',
    )
    expect(
      consentSentence('Birds', [
        { host: 'gpu:8000', place: 'network', role: 'chat' },
        { host: 'rr.example.com', place: 'internet', role: 'rerank' },
      ]),
    ).toContain('gpu:8000 (on your network) and rr.example.com (on the internet, the ranking server)')
  })

  it('adds what to do to the failures a person can fix', () => {
    expect(failureWords({ kind: 'unreachable', message: 'No server answered at this address (connection refused)' })).toBe(
      'No server answered at this address (connection refused). Is the server running?',
    )
    expect(failureWords({ kind: 'refused', message: 'The server said no (400): context length exceeded' })).toBe(
      'The server said no (400): context length exceeded',
    )
  })

  it('keeps the panel between its limits and never wider than half the window', () => {
    expect(clampChatWidth(100, 1600)).toBe(CHAT_MIN)
    expect(clampChatWidth(900, 1600)).toBe(720)
    expect(clampChatWidth(600, 1000)).toBe(500)
  })
})
