/**
 * The keyboard, decided in one place so the window answers a key the same way wherever focus happens to be.
 *
 * A webview has no menu bar, which means these bindings are the menu. Each one is also the answer to something a
 * person tried before it existed: Ctrl+S pressed and nothing happening but a silent autosave two seconds later is
 * not the same as being told "saved".
 */

export type Shortcut =
  | 'palette'
  | 'commands'
  | 'toggle-sidebar'
  | 'chat'
  | 'close-note'
  | 'new-note'
  | 'new-folder'
  | 'rename'
  | 'delete'
  | 'save'
  | 'find'
  | 'search'
  | 'today'
  | 'nav-back'
  | 'nav-forward'
  | 'diagnostics'
  | 'settings'
  | 'close-drawer'
  | 'toggle-reading'

type KeyLike = { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey?: boolean; key: string }

/** `meta` counts as `ctrl`: Windows is the target, and a Mac tester should get the same app. */
export function shortcutFor(event: KeyLike): Shortcut | null {
  const mod = event.ctrlKey || event.metaKey
  const key = event.key.toLowerCase()
  if (!mod && event.altKey && !event.shiftKey) {
    if (key === 'arrowleft') return 'nav-back'
    if (key === 'arrowright') return 'nav-forward'
    return null
  }
  if (!mod) return event.key === 'Escape' ? 'close-drawer' : null
  // Shift is spelled out per binding rather than ignored, so Ctrl+Shift+N cannot also be read as Ctrl+N.
  if (event.shiftKey) {
    switch (key) {
      case 'n':
        return 'new-folder'
      case 'd':
        return 'diagnostics'
      // Ctrl+Shift+P: the palette, already listing commands.
      case 'p':
        return 'commands'
      // Ctrl+Shift+F: global vault search from anywhere, even when Ctrl+F is finding inside the open note.
      case 'f':
        return 'search'
      // Ctrl+Shift+T: Today's tasks and daily note loop.
      case 't':
        return 'today'
      // Ctrl+Shift+E: the reading view and back. Ctrl+E alone stays the editor's inline-code key.
      case 'e':
        return 'toggle-reading'
      default:
        return null
    }
  }
  switch (key) {
    case 'n':
      return 'new-note'
    // Ctrl+P is the palette. Ctrl+K stays the editor's link key, which is what markdown editors agree on.
    case 'p':
      return 'palette'
    case '\\':
      return 'toggle-sidebar'
    // Ctrl+L: the chat beside the note. The editor's own Ctrl+L (select line) is given up for it.
    case 'l':
      return 'chat'
    case 'w':
      return 'close-note'
    case 'r':
      return 'rename'
    // Ctrl+F: find inside the open note (or open vault search when no note is open).
    case 'f':
      return 'find'
    // Ctrl+, is the conventions' key for preferences. Comma without a modifier is a keystroke in a sentence, and
    // Ctrl+Shift+, is nobody's binding — both must fall through rather than throw a panel over the note.
    case ',':
      return 'settings'
    case 's':
      return 'save'
    default:
      return null
  }
}

/** What one press of Escape should dismiss, given what is on screen.
 *
 *  Topmost overlay wins, one step per press. Bare Escape never closes the open note itself (Ctrl+W does): pressing
 *  Escape after clicking a toolbar button or reading a note should never make the document vanish. */
export function escapeAction(facts: {
  /** The palette: the topmost thing whenever it is open. */
  paletteOpen?: boolean
  menuOpen: boolean
  settingsOpen: boolean
  aboutOpen: boolean
  /** A dialog, relink prompt, or trash confirmation. */
  dialogOpen: boolean
  findOpen?: boolean
  drawerOpen: boolean
  noteOpen: boolean
  typing: boolean
}): 'palette' | 'menu' | 'settings' | 'about' | 'dialog' | 'find' | 'drawer' | 'nothing' {
  if (facts.paletteOpen) return 'palette'
  if (facts.menuOpen) return 'menu'
  if (facts.settingsOpen) return 'settings'
  if (facts.aboutOpen) return 'about'
  if (facts.dialogOpen) return 'dialog'
  if (facts.findOpen) return 'find'
  if (facts.drawerOpen) return 'drawer'
  return 'nothing'
}

/** Delete and F2 have no modifier, and are the two bindings that must not fire while someone is typing a note. */
export function bareKeyFor(event: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean }): 'rename' | 'delete' | null {
  if (event.ctrlKey || event.metaKey || event.altKey) return null
  if (event.key === 'F2') return 'rename'
  if (event.key === 'Delete') return 'delete'
  return null
}

/** Whether a keypress belongs to the tree rather than to whatever has focus: typing in CodeMirror or in the
 *  search box must not rename or throw away the selected note. */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false
  // CodeMirror's content element is a `contenteditable` div, which `tagName` alone would call safe to ignore.
  return Boolean(target.closest('input, textarea, [contenteditable="true"], [role="textbox"]'))
}
