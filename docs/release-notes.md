# Jott 0.1.0 — a lighter window

The window felt heavy: a toolbar, a status line, a format bar, a search box and a start page all competed with the
note. This release rebuilds the window around the note. Everything Jott did before, it still does, but most of it now
waits until you ask for it.

Design: `docs/superpowers/specs/2026-12-02-ui-rework-design.md`. Its last section lists where the build differs.
Screenshots of the shipped window are in `docs/superpowers/specs/2026-12-02-ui-rework/shipped-*.png`.

## What you'll see

### The layout

- **A slim sidebar.** At the top is the folder's name: click it for *Open folder…*, recent folders, Settings and
  About. Beside it are **+** (new note), a folder-plus (new folder) and a button that hides the sidebar. Below come a
  search field, the tree, and one status line at the bottom.
- **Ctrl+\ hides and shows the sidebar.** Jott remembers your choice.
- **The tree is quieter.** `.md` is hidden from note names (other suffixes such as `.txt` stay). Rows are slightly
  smaller, and a marker only appears on files np is still waiting on or has refused.
- **A top bar over the note** shows its folder path, its name and whether it is saved. The **⋯** menu holds Earlier
  versions, Rename (F2), Move, Move to trash (Del) and Close (Ctrl+W).
- **The note sits in a centred 700px column** with larger type and more space between lines.

### Finding and doing: the palette

- **Ctrl+P** (or the sidebar's search field) opens one box in the middle of the window. Notes whose *names* match
  appear at once, and np's search *inside* your notes fills in below.
- **Ctrl+Shift+P, or typing `>`**, lists commands instead: new note, new folder, open folder, settings, toggle the
  sidebar, index now, and more.
- **↑ ↓ to choose, Enter to open, Esc to close.**
- **Scores are one click away rather than always shown.** Turn on *show the scores* in the palette's footer. The
  rerank explanation and the switch to the search's own order sit behind the details line under the results.

### Questions and status

- **New note, new folder, rename, move and trash ask in a small dialog** in the middle of the window, not in a form
  squeezed into the sidebar.
- **One status line in the sidebar's corner** says the one thing that matters most: *Up to date*, *3 notes not
  indexed*, *Needs your answer*, np's progress, or *np not found*. Click it for the details: the search mode, the
  model, what the tree markers mean, and *Index now*.
- **Everything else is a notification in the bottom-right corner:** downloads, the embeddings question, version
  history, warnings, notices. A notification that needs an answer stays until you answer it. One that only informs
  you closes by itself after a few seconds.

### Writing

- **The format bar is now a small bubble** that appears over selected text and disappears when the selection does.
  Every button still has its shortcut.

### When nothing is open

- **Your recent notes** for this folder are listed, newest first, with the main shortcuts below them. Jott keeps this
  list itself and writes nothing into your folder.

### Settings

- **One window with a list of sections:** Search, Ranking model, Embeddings, Versions, About. Ctrl+, opens it, and so
  do the gear in the sidebar and the folder menu.

## What went away

- **The daily note's buttons and shortcuts.** The Today page, the today button, Ctrl+T and Ctrl+Shift+T have left the
  window for now. Your daily notes are untouched and open like any other note. The code that carries tasks from day to
  day stays in Jott's core, unused, so it can come back without being rewritten.
- **+ note no longer suggests a dated name** in `daily/`. It suggests `Untitled`, as everywhere else.
- **The status line along the bottom of the window.** Its words are in the sidebar's status item, and its details are
  in that item's popover.

## Not yet tried on Windows

Everything above was built and checked in the browser harness and the automated tests. Nothing has run in the real
Windows app yet. `docs/testing-on-windows.md` §2b-zm is the sheet for that check.
