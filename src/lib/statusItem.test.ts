import { describe, expect, it } from 'vitest'
import { saveWord, statusItem, type ItemFacts } from './statusItem'

const quiet: ItemFacts = { vaultOpen: true, npMissing: false, status: null, awaitingIndex: 0, needsAnswer: false }

describe('statusItem', () => {
  it('says up to date when nothing is owed', () => {
    expect(statusItem(quiet)).toEqual({ text: 'Up to date', tone: 'ok' })
  })
  it('puts a missing np above everything else', () => {
    expect(statusItem({ ...quiet, npMissing: true, awaitingIndex: 3 }).text).toBe('np not found')
  })
  it('says there is no folder before saying anything about an index', () => {
    expect(statusItem({ ...quiet, vaultOpen: false })).toEqual({ text: 'No folder open', tone: 'off' })
  })
  it('turns np counters into a percentage, and draws no number without them', () => {
    expect(statusItem({ ...quiet, status: { text: 'embedding 3/12 chunks', tone: 'busy', progress: { done: 3, total: 12, memberIndex: 0, memberCount: 1 } } }).text).toBe('Indexing 25 %')
    expect(statusItem({ ...quiet, status: { text: 'scanning…', tone: 'busy' } }).text).toBe('Indexing…')
  })
  it('asks for an answer before counting waiting notes', () => {
    expect(statusItem({ ...quiet, needsAnswer: true, awaitingIndex: 2 }).text).toBe('Needs your answer')
  })
  it('counts notes not indexed yet', () => {
    expect(statusItem({ ...quiet, awaitingIndex: 1 }).text).toBe('1 note not indexed')
    expect(statusItem({ ...quiet, awaitingIndex: 4 })).toEqual({ text: '4 notes not indexed', tone: 'warn' })
  })
})

describe('saveWord', () => {
  it('says nothing for a note nobody changed', () => {
    expect(saveWord('clean')).toBe('')
    expect(saveWord('dirty')).toBe('Unsaved')
    expect(saveWord('conflict')).toBe('Changed on disk')
  })
})
