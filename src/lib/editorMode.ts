// How the note is shown, and the editor choices the settings panel owns. Remembered per app, like the search choices
// (`searchSettings.ts`): read with a storage that may throw, and anything this version cannot parse reads as the
// default.

/** Five ways to show one buffer. The text is the same in all of them; only what is drawn changes.
 *
 *  - `source`: the raw markdown, monospace, nothing styled away.
 *  - `styled`: markdown that reads like its rendering, markers faded (the editor Jott has always had).
 *  - `live`: like `styled`, with the markers hidden except on the lines the caret is on.
 *  - `reading`: the rendered note, not editable.
 *  - `split`: the raw markdown on the left, the rendered note on the right, scrolled together. */
export type ViewMode = 'source' | 'styled' | 'live' | 'reading' | 'split'

export const VIEW_MODES: readonly ViewMode[] = ['source', 'styled', 'live', 'split', 'reading']

export const MODE_LABEL: Record<ViewMode, string> = {
  source: 'Source',
  styled: 'Styled',
  live: 'Live preview',
  split: 'Split',
  reading: 'Reading',
}

export const MODE_TITLE: Record<ViewMode, string> = {
  source: 'Source: the raw markdown, exactly as it is in the file',
  styled: 'Styled: markdown that reads like its rendering, with its markers faded',
  live: 'Live preview: markers hidden except on the line you are editing',
  split: 'Split: raw markdown on the left, the rendered note on the right',
  reading: 'Reading: the rendered note (Ctrl+Shift+E)',
}

export const VIEW_KEY = 'jott.editor.mode'
export const TOOLBAR_KEY = 'jott.editor.toolbar'
export const LINE_NUMBERS_KEY = 'jott.editor.lineNumbers'
export const SPLIT_KEY = 'jott.editor.split'

export interface EditorSettings {
  mode: ViewMode
  /** The formatting toolbar above the note. */
  toolbar: boolean
  /** Line numbers in Source and Split, where the text is the file. */
  lineNumbers: boolean
  /** The editor's share of the split view, 0.2–0.8. */
  split: number
}

export const EDITOR_DEFAULTS: EditorSettings = { mode: 'live', toolbar: true, lineNumbers: true, split: 0.5 }

type Store = Pick<Storage, 'getItem'>
type WritableStore = Pick<Storage, 'setItem'>

export function clampSplit(value: number): number {
  if (!Number.isFinite(value)) return EDITOR_DEFAULTS.split
  return Math.min(0.8, Math.max(0.2, value))
}

export function loadEditorSettings(store: Store | null | undefined): EditorSettings {
  let mode: string | null = null
  let toolbar: string | null = null
  let lineNumbers: string | null = null
  let split: string | null = null
  try {
    mode = store?.getItem(VIEW_KEY) ?? null
    toolbar = store?.getItem(TOOLBAR_KEY) ?? null
    lineNumbers = store?.getItem(LINE_NUMBERS_KEY) ?? null
    split = store?.getItem(SPLIT_KEY) ?? null
  } catch {
    return { ...EDITOR_DEFAULTS }
  }
  return {
    mode: VIEW_MODES.includes(mode as ViewMode) ? (mode as ViewMode) : EDITOR_DEFAULTS.mode,
    toolbar: toolbar !== '0',
    lineNumbers: lineNumbers !== '0',
    split: split === null ? EDITOR_DEFAULTS.split : clampSplit(Number(split)),
  }
}

export function saveEditorSettings(store: WritableStore | null | undefined, settings: EditorSettings): void {
  try {
    store?.setItem(VIEW_KEY, settings.mode)
    store?.setItem(TOOLBAR_KEY, settings.toolbar ? '1' : '0')
    store?.setItem(LINE_NUMBERS_KEY, settings.lineNumbers ? '1' : '0')
    store?.setItem(SPLIT_KEY, String(clampSplit(settings.split)))
  } catch {
    // The choice stands for this window either way.
  }
}

/** Ctrl+Shift+E: to the reading view and back to the editing mode the note was in. */
export function toggleReading(current: ViewMode, lastEditing: ViewMode): ViewMode {
  if (current !== 'reading') return 'reading'
  return lastEditing === 'reading' ? EDITOR_DEFAULTS.mode : lastEditing
}

/** Whether the buffer is on screen and can be typed in. */
export const showsEditor = (mode: ViewMode) => mode !== 'reading'
/** Whether the rendered note is on screen. */
export const showsPreview = (mode: ViewMode) => mode === 'reading' || mode === 'split'
