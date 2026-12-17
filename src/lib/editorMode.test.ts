import { describe, expect, it } from 'vitest'
import { EDITOR_DEFAULTS, LINE_NUMBERS_KEY, SPLIT_KEY, TOOLBAR_KEY, VIEW_KEY, loadEditorSettings, saveEditorSettings, toggleReading } from './editorMode'

const store = (entries: Record<string, string>) => ({ getItem: (k: string) => entries[k] ?? null })

describe('editor settings', () => {
  it('reads what this version wrote and defaults anything else', () => {
    expect(loadEditorSettings(store({}))).toEqual(EDITOR_DEFAULTS)
    expect(loadEditorSettings(store({ [VIEW_KEY]: 'split', [TOOLBAR_KEY]: '0', [LINE_NUMBERS_KEY]: '0', [SPLIT_KEY]: '0.95' }))).toEqual({
      mode: 'split',
      toolbar: false,
      lineNumbers: false,
      split: 0.8,
    })
    expect(loadEditorSettings(store({ [VIEW_KEY]: 'SPLIT', [SPLIT_KEY]: 'wide' }))).toEqual(EDITOR_DEFAULTS)
    expect(loadEditorSettings({ getItem: () => { throw new Error('denied') } })).toEqual(EDITOR_DEFAULTS)
  })

  it('round-trips through storage', () => {
    const written: Record<string, string> = {}
    saveEditorSettings({ setItem: (k, v) => void (written[k] = v) }, { mode: 'source', toolbar: false, lineNumbers: true, split: 0.3 })
    expect(loadEditorSettings(store(written))).toEqual({ mode: 'source', toolbar: false, lineNumbers: true, split: 0.3 })
  })

  it('toggles to the reading view and back to the mode the note was edited in', () => {
    expect(toggleReading('split', 'split')).toBe('reading')
    expect(toggleReading('reading', 'source')).toBe('source')
    expect(toggleReading('reading', 'reading')).toBe(EDITOR_DEFAULTS.mode)
  })
})
