# A calmer window — design for reworking Jott's UI

After testing 0.0.35, the verdict was that the window is "chonky", "hard to handle" and "difficult to use", and that
the problem is the approach rather than any one control. This document proposes a new window and leaves every
behaviour underneath it alone. The daily note stays out of the UI for now.

Pictures: `2026-12-02-ui-rework/*.png`, rendered from `2026-12-02-ui-rework-mockup.html`. Open the HTML in a browser
and add `#note`, `#palette`, `#commands`, `#empty`, `#prompt`, `#status` or `#note,dark` to the URL to pick a state.
The mockup is a static picture: none of it is wired up, and it is not part of the app.

## Why the current window feels heavy

These were read from the harness at 1280×800 (`npm run ui`):

1. **Everything is always on screen.** The sidebar alone holds a vault header (Open…, a recents dropdown, Settings and
   About), a search box, seven bordered word-buttons, the tree, a state legend, a paragraph about file formats, an
   "Index now" card, consent and embeddings cards, warnings and notices. Four of the seven buttons are disabled
   whenever no note is open, and they take up room anyway.
2. **Search takes the tree's place.** Typing hides the tree. Each result row shows the search's numbers ("model 1.5",
   "moved up from #3"), and the list ends with a paragraph of caveats. All of it is correct, and almost none of it
   helps someone find a note.
3. **Questions push the page down.** New note, rename, move, trash confirmation, the versions hint and both download
   strips are inline bands above the editor, so the text jumps whenever one appears.
4. **There are two status bars.** The editor's own strip ("up to date") sits above the window's status line (mode
   word, model dot, "idle" and an `[embed]` button).
5. **There is no single entry point for doing things.** An action lives in whichever place it was added: the toolbar,
   a right-click menu, a shortcut, or Settings.

## Principles

- **The note is the window.** Chrome stays out of sight until it is needed, and it never moves the text.
- **One place to find, one place to act.** A palette (Ctrl+P) finds notes and runs commands. Every action in the app is
  a palette command, and a shortcut or a menu is only a faster route to one.
- **State is quiet until it needs you.** Index state, downloads and consent move out of the sidebar, into one status
  item and a corner for toasts. Anything that needs an answer gets one card, never a band across the page.
- **Detail is one step away, not deleted.** Scores, the rerank reorder, raw np sentences and diagnostics all remain,
  behind a click.

## The new window

### Layout (`note.png`)

```
┌──────────────┬──────────────────────────────────────────────┐
│ Notes ▾  + ◫ │ field-log / kestrel   Saved               ⋯  │  ← 40 px, no borders
│ [Search… ^P] │                                              │
│ ▸ daily      │         # Kestrel notes                      │
│ ▾ field-log  │         The kestrel sat on the gatepost…     │
│   2026-11-14 │                                              │
│   2026-11-15°│         (700 px column, 15.5 px type)        │
│ ▸ projects   │                                              │
│   kestrel    │                                              │
│ ● Up to date⚙│                                              │
└──────────────┴──────────────────────────────────────────────┘
```

- **Sidebar, 248 px by default, still resizable, and now collapsible** (Ctrl+\, or the ◫ button). From top to bottom:
  - the vault name, which opens a menu with Open folder…, the recent folders, Settings and About;
  - a **+** that makes a new note;
  - the collapse button;
  - a search field that is really a button opening the palette;
  - the tree;
  - a footer holding one status item and the Settings gear.

  Nothing else lives there. Folder creation, rename, move and delete move to the row menu and the palette.
- **Tree rows lose their noise.**
  - The `.md` suffix is hidden, while every other suffix is shown (`scratch.txt`, `gatepost.png`), so a non-note is
    still visibly a non-note.
  - The per-row state dot is drawn only where something is owed: a hollow ring for "not indexed yet", ! for "refused".
    A fully indexed note gets no mark, because the normal state needs none.
  - The legend and the formats paragraph move to the status popover.
  - `INDEX.md` stays greyed and read-only.
- **The top bar** holds the breadcrumb (folder muted, note name strong), the save state as one quiet word (Saved,
  Saving…, Unsaved, Changed on disk), and a **⋯ menu**: Versions…, Rename…, Move to…, Show in folder, Move to trash,
  Close. With no note open, the bar is empty.
- **The editor column** is 700 px wide, set in 15.5 px type with more line height, and the H1 renders large. The fixed
  format bar goes, replaced by a **selection bubble** (B, I, Link, Code, H, Task) that appears over selected text and
  disappears when the selection does. Every format keeps its shortcut.
- **The editor's own status strip goes.** What it said moves into the save word in the top bar.

### Palette: search and commands in one box (`palette.png`, `commands.png`)

Ctrl+P (and Ctrl+F, so nobody has to unlearn it) opens a centred box over the page. Ctrl+K stays the editor's link
shortcut.

- **Notes:** an instant, local match on file names from the tree listing, with no np round trip. This makes the palette
  a quick switcher even when np is missing.
- **In your notes:** np's hybrid search, run while you type exactly as today, keeping the prefix widening, the rerank
  and the semantic mode from Settings. A row shows the note name, its folder in grey, and the snippet with matches
  highlighted. A meaning-only hit carries the tag *by meaning*, which keeps decision 13: no highlight, and words
  saying why.
- **Detail:** the numbers, *moved from #3*, *show the search's own order* and the caveat sentences move to a **details
  line** at the bottom of the list, collapsed to one line that expands on click. The empty-result sentences
  (`emptySearchSentence`, `semanticEmptySentence`) and the *try matching word beginnings* offer stay as they are,
  because they are the answer whenever nothing matched.
- **Commands:** type `>` (or press Ctrl+Shift+P) to filter commands instead. The full list: new note, new folder,
  rename, move, delete, close note, versions, toggle sidebar, open folder, a recent folder, settings, about,
  diagnostics, index now, and allow the embeddings download. Each row shows its shortcut, so the palette also teaches
  the keyboard.
- Up and Down move, Enter opens or runs, Escape closes. The search's own state (`searchState.ts`) is reused; only the
  surface changes.

### Questions as small modals (`prompt.png`)

New note, new folder, rename, move and the trash confirmation become one **Prompt** component: a 420 px card centred
over a dimmed window. It keeps everything the inline forms do today:
- a prefilled, selected name (decision 20);
- *create and move* into a new folder;
- the blocked sentence with *Choose a folder*;
- `dialogSaid`.

The page underneath no longer moves.

### Status: one item, one popover, one corner (`status.png`)

- **The sidebar footer item** shows a dot and a few words: *Up to date*, *Indexing 9 of 10*, *4 notes not indexed*,
  *np not found*. Clicking it opens a **popover** with what the status line, the model dot, the legend, the formats
  notice and the "Index now" card say today, plus the two actions: **Index now** and **Search settings…**
- **Progress** also shows as a 2 px bar along the top edge of the editor, drawn only from np's counters, as now (an
  unknown total is drawn as movement, never as 0 %).
- **Toasts, bottom right**, one stack:
  - both model downloads, with byte counts;
  - the consent question, with *Allow the download*, until it is answered;
  - *model ready*;
  - the versions hint (*Show me / Not now*);
  - notices and backend warnings, shown as written.

  A toast that needs an answer stays until it gets one; an informational toast leaves after a few seconds and can be
  read again in the popover. This puts the tester's requirement that a download cannot be overlooked into one corner
  that is always watched, instead of a band across the page.
- **The window status line goes.** Everything it held is in the item, the popover and the toasts.

### Empty state (`empty.png`)

With a folder open and no note on screen, the pane shows **Recent**: the last few notes opened, newest first, from a
list the window keeps in local storage per vault. Below them is one line of shortcut hints. Today's tasks are not
shown there (see *Daily note* below).

With no folder open, the pane shows one sentence and an **Open a folder** button, plus *np not found* and its install
hint when that applies.

### Settings and About

**Settings** becomes a centred modal with a left-hand section list: Search, Embeddings, Ranking model, Versions, About.
**About** becomes a section of Settings and no longer has its own panel. Diagnostics opens from About, by Ctrl+Shift+D,
or from the palette. The drawer itself is unchanged. What each section contains does not change.

### Look

The palette tokens in `app.css` stay (paper, ink and the mixes), with:
- one accent colour for focus, selection, links, progress and ticked boxes;
- a slightly darker sidebar surface;
- no borders on toolbar buttons;
- 26 px icon buttons using a small inline SVG set kept in `src/lib/icons.ts`.

The icons add no new dependency: six strokes are not worth a package. Light and dark both come from
`prefers-color-scheme`, as now.

## Keyboard

| Key | Before | After |
|---|---|---|
| Ctrl+P | — | Palette (notes and search) |
| Ctrl+Shift+P | — | Palette in command mode |
| Ctrl+F | Focus the sidebar search | Palette |
| Ctrl+\ | — | Toggle sidebar |
| Ctrl+N, Ctrl+Shift+N, Ctrl+R | New note, new folder, rename (inline form) | Same, as a modal |
| Ctrl+W | — | Close note (Escape still closes it when the editor is not focused) |
| Ctrl+S, Ctrl+,, Ctrl+Shift+D | Unchanged | Unchanged |
| Ctrl+T, Ctrl+Shift+T | Today page, today's note | **Removed with the daily note** (see below) |

## Daily note

The daily note stays out of the UI for now. Concretely:
- the `Today` start page, the *today* button, Ctrl+T and Ctrl+Shift+T leave the window;
- the `+ note` suggestion inside `daily/` goes back to `Untitled`.

The core side stays as it is: `list_items`, `open_today`, `new_day_note`, `set_task_done` and their tests, and the
`Today.svelte` and `today.ts` files. Nothing calls them from the window, so bringing the daily loop back later is a UI
change, not a rewrite. Notes in `daily/` remain ordinary notes in the tree. In the editor, Ctrl+Enter and clicking a
box still tick tasks.

## What does not change

- Every IPC command, `jott-core`, `jott-history`, np and how Jott talks to it.
- The editor's behaviour: link completion, Tab and list renumbering, URL paste, the save, mirror and conflict rules,
  read-only notes.
- The ingest policy, consent rules and diagnostics.
- Every pure module under `src/lib` stays and keeps its tests (`searchState`, `scoreLabel`, `statusLine`,
  `modelStatus`, `noteName`, `tree` and the rest). Only `.svelte` files and the shortcut map change.

## How it gets built

`App.svelte` (about 2,500 lines) is split along the new layout, so that no file has to know about the whole window:

| New component | Takes over |
|---|---|
| `Sidebar.svelte` | Vault menu, the + button, the search trigger, `Tree`, the footer |
| `TopBar.svelte` | Breadcrumb, save word, ⋯ menu |
| `Palette.svelte` + `palette.ts` | Search results and commands; `palette.ts` holds the command list and name matching (pure, tested) |
| `Prompt.svelte` | Every inline form and the trash confirmation |
| `StatusItem.svelte` + `StatusPopover.svelte` | `StatusLine`, the model dot, the legend, the first-pass cards |
| `Toasts.svelte` + `toasts.ts` | Download strips, consent card, notices, warnings, history hint; `toasts.ts` holds the queue rules (pure, tested) |
| `EmptyState.svelte` + `recent.ts` | The start page |

`App.svelte` keeps the session state and the IPC calls and becomes the wiring between these components.

The work goes on one branch, `feat/ui-rework`, with one commit per component. Each commit leaves the app working and
the tests passing:
1. Shell: layout, collapsible sidebar, top bar, look.
2. Prompt modal.
3. Palette, which replaces the sidebar search.
4. Status item, popover and toasts, which replace the status line and the sidebar cards.
5. Empty state, and the daily note's removal from the window.
6. Settings and About merged; editor selection bubble.

**Tests.** The smoke tests address the window through `data-testid`s. Where a control survives in a new place, it
keeps its testid, so the test changes only in how it reaches the control (opening the palette, the ⋯ menu or the
popover first). Tests for removed surfaces (the Today page, the window status line) are deleted along with those
surfaces, and tests for their replacements are added in the same commit. Each step is checked in the harness with a
screenshot, and screenshots of the finished window go into the release notes.

**Release.** 0.1.0, because the whole window changed. The Windows sheet in `docs/testing-on-windows.md` gets a new
section for the device check, since this has to be tried on the laptop before it can be called done.

## Decisions taken in this design (correct any of them on review)

1. **Ctrl+P for the palette, not Ctrl+K.** Ctrl+K already inserts a link, and markdown editors agree on that.
2. **Scores are hidden behind a details line, not deleted.** They were asked for as a similarity score, so they stay
   one click away.
3. **The format bar becomes a selection bubble.** It is the biggest piece of chrome over the text, and every button on
   it has a shortcut.
4. **`.md` is hidden in the tree; other suffixes stay.**
5. **Recent notes replace the start page.** Recent is kept by the window in local storage, per vault, and nothing is
   written into the vault.
6. **The daily-loop code stays in core, unused by the window**, rather than being deleted.

## Where the build differs from this design

What shipped, where it is not what the sections above say:

- **Progress bar.** The 2px bar runs along the top edge of the sidebar's status footer, above the status item that
  names the work, rather than along the top of the editor. That way it is also visible when no note is open.
- **Sidebar minimum.** The sidebar can be dragged down to 200px, so the narrower minimum suits the slimmer column.
- **+ note and + folder show with no folder open.** The prompt that opens then says a folder is needed and offers to
  choose one, which explains more than a missing button does.
- **Name matches are not removed from the search hits.** A note can appear both under *Notes* (its name matched) and
  under *In your notes* (its text matched). The two lists answer different questions, and removing one copy would hide
  why the note matched.
- **While np is busy or warning, the status item shows np's own words.** It does not swap them for a short summary,
  because "indexing 40 of 212" says more than "Indexing".
- **Scores are behind a *show the scores* toggle** in the palette footer, rather than inside the details line. The
  details line holds only the rerank explanation and the order switch.
- **Components.** The status item is a button in `Sidebar.svelte` whose words come from `statusItem.ts`. The toasts
  are one `Toast.svelte` that `App.svelte` stacks, with the rules in `toasts.ts`. There is no separate
  `StatusItem.svelte` or `Toasts.svelte`.
- **Commits.** The window landed as one commit after the pure modules, not six. Moving the smoke tests over one
  surface at a time would have left the suite red between steps.
