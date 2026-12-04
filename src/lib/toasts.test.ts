import { describe, expect, it } from 'vitest'
import { INFO_MS, lifetime, staysUntilAnswered } from './toasts'

describe('toasts', () => {
  it('keeps questions and downloads until they are done', () => {
    for (const kind of ['download', 'rerank-download', 'consent', 'models-intro', 'history-hint', 'problem'] as const) {
      expect(staysUntilAnswered(kind)).toBe(true)
      expect(lifetime(kind)).toBeNull()
    }
  })
  it('lets news go by itself', () => {
    for (const kind of ['notice', 'model-ready', 'warning'] as const) expect(lifetime(kind)).toBe(INFO_MS)
  })
})
