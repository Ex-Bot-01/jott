import { describe, expect, it } from 'vitest'
import { downloading, embeddingRow, needsSwitchingOn, rerankerRow, showModelsIntro, sizeWords } from './models'
import type { EmbeddingModelStatus, RerankerStatus } from './ipc'

const embedding = (over: Partial<EmbeddingModelStatus> = {}): EmbeddingModelStatus => ({
  modelId: 'embeddinggemma-2',
  present: false,
  bytesTotal: 309_855_456,
  downloading: null,
  busy: null,
  error: null,
  enabled: false,
  external: false,
  ...over,
})

const reranker = (over: Partial<RerankerStatus> = {}): RerankerStatus =>
  ({
    supported: true,
    npVersion: '0.9.0',
    modelId: 'bge-reranker-v2-m3',
    present: false,
    state: 'absent',
    downloading: null,
    busy: null,
    error: null,
    manual: { url: 'https://example.invalid/m.gguf', fileName: 'm.gguf', bytes: 636 * 1024 * 1024, sha256: 'ab' },
    topN: null,
    topNDefault: 5,
    configPath: null,
    ...over,
  }) as RerankerStatus

describe('the embedding row', () => {
  it('offers a download, says why it matters, and names the size', () => {
    const row = embeddingRow(embedding())
    expect(row.action).toBe('download')
    expect(row.role).toMatch(/^Highly recommended/)
    expect(row.state).toBe('Not downloaded (296 MB). Search finds words only until it is.')
  })

  it('shows progress from counted bytes and offers Cancel only for its own download', () => {
    const ours = embeddingRow(embedding({ busy: 'fetching', downloading: { modelId: 'embeddinggemma-2', bytesDone: 100 * 1024 * 1024, bytesTotal: 309_855_456 } }))
    expect(ours.state).toBe('Downloading embeddinggemma-2 · 100 MB of 296 MB')
    expect(ours.progress).toEqual({ done: 100 * 1024 * 1024, total: 309_855_456 })
    expect(ours.action).toBe('cancel')
    const theirs = embeddingRow(embedding({ downloading: { modelId: 'embeddinggemma-2', bytesDone: 1, bytesTotal: null } }))
    expect(theirs.action).toBeNull()
  })

  it('reads ready only once embeddings are switched on', () => {
    expect(embeddingRow(embedding({ present: true })).ready).toBe(false)
    expect(embeddingRow(embedding({ present: true, enabled: true }))).toMatchObject({ ready: true, action: null })
    expect(embeddingRow(embedding({ external: true })).state).toContain('embedding server')
  })

  it("carries note-processor's words when the download failed, with a way to try again", () => {
    expect(embeddingRow(embedding({ error: 'could not resolve host' }))).toMatchObject({ action: 'retry', state: 'The download failed: could not resolve host' })
  })
})

describe('the ranking row', () => {
  it('is optional, and downloads only when asked', () => {
    const row = rerankerRow(reranker(), false)
    expect(row.role).toMatch(/^Optional/)
    expect(row.action).toBe('download')
    expect(row.state).toBe('Not downloaded (636 MB).')
  })

  it('says when this note-processor cannot rerank at all', () => {
    expect(rerankerRow(reranker({ supported: false, npVersion: '0.6.1' }), false)).toMatchObject({ action: null, state: expect.stringContaining('0.6.1') })
  })

  it('points at the by-hand path when the fetch failed', () => {
    expect(rerankerRow(reranker({ error: 'certificate refused' }), false).state).toContain('your browser can')
  })
})

describe('the window around the rows', () => {
  it('keeps asking while anything moves', () => {
    expect(downloading(embedding(), reranker())).toBe(false)
    expect(downloading(embedding({ busy: 'fetching' }), null)).toBe(true)
    expect(downloading(null, reranker({ busy: 'installing' }))).toBe(true)
  })

  it('switches embeddings on once the downloaded model is there, and only then', () => {
    expect(needsSwitchingOn(embedding({ present: true }))).toBe(true)
    expect(needsSwitchingOn(embedding({ present: true, busy: 'fetching' }))).toBe(false)
    expect(needsSwitchingOn(embedding({ present: true, enabled: true }))).toBe(false)
    expect(needsSwitchingOn(embedding())).toBe(false)
  })

  it('shows the first-start card once, and never to somebody who already has embeddings', () => {
    expect(showModelsIntro(false, embedding())).toBe(true)
    expect(showModelsIntro(true, embedding())).toBe(false)
    expect(showModelsIntro(false, embedding({ enabled: true, present: true }))).toBe(false)
    expect(showModelsIntro(false, embedding({ present: true }))).toBe(false)
    expect(showModelsIntro(false, null)).toBe(false)
  })

  it('writes sizes the way a person reads them', () => {
    expect(sizeWords(null)).toBeNull()
    expect(sizeWords(636 * 1024 * 1024)).toBe('636 MB')
    expect(sizeWords(2.5 * 1024 * 1024 * 1024)).toBe('2.5 GB')
  })
})
