# Jott 0.0.35 — writing with less friction, and feedback you can see

Issue #34 asked for a smoother way of writing notes, a richer editor, clearer feedback about the ranking model, and
a fix for a white stripe. This release delivers all of it except the stripe, which could not be reproduced; see the
end of this page. It also fixes issue #33: the download bar now appears when a download starts, not when a later
check happens to notice it.

Design: `docs/superpowers/specs/2026-12-01-issue-34-writing-and-feedback-design.md`, with the answers given on
review.

## What you'll see

### Writing

- **Links complete as you type.** Type `[[` (or `](` after link text) and a list of your notes opens. Names that
  start with what you typed come first, newest first, and a folder is shown when two notes share a name. Choosing one
  writes a standard markdown link relative to the note you are in: `[[kes` becomes `[kestrel](../kestrel.md)`. A
  path with a space is written as `<…>`, because that is the form note-processor resolves. `[[…]]` itself never
  lands in the file, so notes stay readable by every other markdown tool.
- **Tab moves a list item with its sub-items.** Before, Tab added two spaces to one line, so an item's children stayed
  behind and became its siblings. Under a numbered item, two spaces did not nest at all. Now Tab nests the item and
  everything under it where markdown nests it, and Shift+Tab moves them back out. One press is one undo step.
- **Numbered lists renumber themselves** when Tab moves an item: a new sub-list starts at 1, and the list it left
  closes the gap.
- **Tick a task where it is written.** **Ctrl+Enter** ticks or unticks the tasks on the selected lines. A click on a
  `[ ]` box ticks it too, and boxes show a pointer. Only the character between the brackets changes, so a task's
  `^t-` ID stays where it is.
- **Paste a URL over selected text** and it becomes `[text](url)`.

### Starting a note

- **+ note opens with a name already there.** The dialog stays, as asked, but it no longer opens empty and without
  the cursor. It suggests `Untitled` (then `Untitled 2`, and so on), or in `daily/` a further note of today such as
  `2026-12-01-note`. The name is selected with the cursor in the box, so Enter accepts it and typing replaces it.
  This works the same from the toolbar, Ctrl+N and a folder's menu.
- **Ctrl+Shift+T** opens today's note from any screen, creating it if needed, with the cursor at its end, ready to
  type.

### Search and the ranking model

- **The numbers run with the rows.** After the ranking model reordered the results, each row still showed the
  search's own score, so the list read 0.0159, 0.0161, 0.0164 from the top, which looked sorted backwards. A
  reordered row now shows the model's score (*model 4.2*). Its tooltip says what that score is and what the search's
  own figure was.
- **The summary says what moved**: *top 3 reordered by the ranking model · field-log/2026-11-15.md moved from #3 to
  #1*. Beside it, **show the search's own order** swaps in the list as the search ranked it, and back. Both lists are
  already loaded, so this sends nothing to np.
- **The ranking model's download shows on the main screen.** It gets the same strip across the note pane as the
  embedding model's download, with np's byte counts. Before, it appeared only in Settings.

### Fixes

- **The download bar starts when the download does (issue #33).** After *Index now*, *Allow the download* or *Try
  again*, Jott watches for a download for 30 seconds, whatever the first check said. np writes its download marker a
  moment after indexing starts, and the bar used to need a lucky check to appear. A status check that fails now keeps
  the bar instead of erasing it mid-download.
- **A short window no longer paints the sidebar over the status bar.** The tree and the result list scroll instead.
  With room to spare, the sidebar looks exactly as before.

## What I measured before shipping it

- 589 front-end tests pass, including new window tests for each item above:
  - link completion through CodeMirror's own commands;
  - Tab with sub-items, numbered lists and one-step undo;
  - Ctrl+Enter and the box marks;
  - the prefilled, focused dialog;
  - Ctrl+Shift+T landing at the end of today's note;
  - both download strips;
  - the reorder summary and its toggle.
- The two issue #33 fixes were checked the hard way: with either fix taken out, its test fails.
- In the browser harness, a real mouse click on a task box ticked it, the completion list opened on `[[`, and the
  reordered search read *model 1.5, 0.5, −0.5* from the top.
- The Rust side is unchanged in this release. `jott-core`'s 426 tests and `jott-history`'s 33 still apply.

**Not measured here, and I am not claiming it:** no Windows machine has run this installer yet.
`docs/testing-on-windows.md` §2b-zl is the sheet.

## What this release deliberately does not claim

- **The white stripe is not fixed.** It did not show in the harness at any window size tried (1280×860, 1280×430,
  1536×820 at 125% and 150%), in light or dark mode. The only stray paint found was the sidebar overflow above, which
  is fixed. A screenshot from the machine that shows the stripe is the next step.
- **The completion list keeps CodeMirror's own look** (a monospace list) rather than Jott's font and colours.
- **No rich-text editor and no word completion.** Notes stay plain markdown that other tools read, and conflict
  detection compares bytes. The design explains why.

## Upgrading

Install over 0.0.34. Nothing re-indexes and nothing is downloaded by the upgrade itself. The np inside is still
0.9.0.
