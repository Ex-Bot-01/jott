import { describe, expect, it } from 'vitest'
import { needFor, saveWord, statusItem, type ItemFacts, type NeedFacts } from './statusItem'

const quiet: ItemFacts = { vaultOpen: true, npMissing: false, status: null, awaitingIndex: 0, needs: null }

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
  it('says what np says while it works', () => {
    expect(statusItem({ ...quiet, status: { text: 'embedding 3/12 chunks', tone: 'busy', progress: { done: 3, total: 12, memberIndex: 0, memberCount: 1 } } })).toEqual({ text: 'embedding 3/12 chunks', tone: 'busy' })
  })
  it('names what the folder needs before counting waiting notes', () => {
    expect(statusItem({ ...quiet, needs: 'Meaning search off', awaitingIndex: 2 })).toEqual({ text: 'Meaning search off', tone: 'warn' })
  })
  it('counts notes not indexed yet', () => {
    expect(statusItem({ ...quiet, awaitingIndex: 1 }).text).toBe('1 note not indexed')
    expect(statusItem({ ...quiet, awaitingIndex: 4 })).toEqual({ text: '4 notes not indexed', tone: 'warn' })
  })
})

describe('needFor', () => {
  const none: NeedFacts = { serverAsk: null, serverReady: false, serverInUse: false, modelAsked: false, cardShown: false }

  it('asks nothing of a folder whose vectors come from a server it may use', () => {
    // The report: an external embedding server was set up and the sidebar still said "Needs your answer".
    expect(needFor({ ...none, serverReady: true, serverInUse: true, modelAsked: true, cardShown: true })).toBeNull()
    expect(needFor(none)).toBeNull()
  })
  it('offers the server that is set up rather than a model download, naming where notes would go', () => {
    expect(needFor({ ...none, serverReady: true, serverHost: 'api.example.com', cardShown: true })).toMatchObject({
      word: 'Embedding server not in use',
      action: 'useServer',
      sentence: expect.stringContaining('at api.example.com'),
    })
    expect(needFor({ ...none, modelAsked: true })).toMatchObject({ word: 'Meaning search off', action: 'models' })
  })
  it('asks a folder to allow the server, naming it, or to set one up when np names one Jott does not know', () => {
    expect(needFor({ ...none, serverInUse: true, serverAsk: { host: 'api.example.com' } })?.sentence).toContain('api.example.com')
    expect(needFor({ ...none, serverAsk: { host: null } })?.action).toBe('endpoints')
  })
})

describe('saveWord', () => {
  it('says nothing for a note nobody changed', () => {
    expect(saveWord('clean')).toBe('')
    expect(saveWord('dirty')).toBe('Unsaved')
    expect(saveWord('conflict')).toBe('Changed on disk')
  })
})
