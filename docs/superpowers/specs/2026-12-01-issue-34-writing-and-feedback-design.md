# Writing notes with less friction, and feedback you can see — design (issue #34, second part)

Issue #34 asks for a richer editor, a smoother way of writing notes, a visible reranker download, a clearer account of
what the reranker changed, and no white stripe. Three of those were defects and are fixed on
`fix/issue-34-first-pass`:
- Tab moves a list item together with its sub-items.
- A reordered result shows the ranking model's score, so the numbers run with the rows.
- In a short window the sidebar scrolls instead of painting over the status strip.

This document is about the rest. Those are features, so they are argued here before any code exists.

## What was checked before writing this

- **Tab** was never "inserting a tab character". It has indented by two spaces since the first editor build. The real
  gaps were the sub-items and numbered lists, and those are what the first pass fixed.
- **The white stripe** could not be reproduced in the browser harness at 1280×860, 1280×430, 1536×820 at 125% and
  150% scaling, in light or dark mode, with the start page, a note, or search results on screen. The only stray paint
  found was the sidebar overflowing in a short window, which is now fixed. A screenshot from the machine that shows
  the stripe is needed before anything else is changed for it.
- **Link autocompletion** was agreed long ago (NOTES.md, decision 6) and never built. Nothing in `src/` completes
  anything today.
- **A reranker download** is shown only in **Settings → Reranking** (*Downloading the ranking model… N of 606 MB*).
  The embedding model's download gets a strip in the main window. The reranker's has nothing outside Settings.

## Proposals, each one small enough to ship alone

### 1. Link autocompletion while typing (recommended first)

Typing `[[`, or `](` after link text, opens a list of the vault's notes, filtered as you type and with the most
recently edited first. Enter inserts a relative markdown link (`[Kestrel notes](kestrel.md)`), which is the form np
already resolves.
- It uses `@codemirror/autocomplete`. That is a new dependency, but it comes from the same project as the editor.
- The note list is the tree listing the window already has, so completing costs no np round trip and works without
  np.
- A name that exists twice in different folders shows its folder, and the folder is never guessed.

### 2. Small editing helpers

- **Ctrl+Enter** ticks or unticks the task on the caret's line, as the start page does.
- **Click a checkbox** in the editor to tick it. The `[ ]` gets a pointer cursor; clicking it toggles the box and
  nothing else.
- **Paste a URL over selected text** to make a link. The markdown pack already has this (`pasteURLAsLink`), and it
  only needs installing.
- **Renumbering a numbered list**: inserting or moving an item renumbers the items after it at the same level.

Each one is a single keymap or extension with a pure helper and tests, like `listIndent.ts`.

### 3. Fewer steps to start writing

Today, writing something down means: **+ note**, type a name in a dialog, then type the note. Proposed:
- **+ note** creates `Untitled.md` (or `Untitled 2.md`, and so on) in the folder in view and opens it straight away.
  Its first heading becomes the file name on the first save, unless the file was renamed by hand.
- **Ctrl+Shift+T** opens today's daily note at the end of its *Notes* section, so a passing thought is two keys away
  from any screen.

Renaming on first save touches links: a rename already asks about incoming links. A note that is seconds old has none,
so the rename stays silent for it, and only then.

### 4. The reranker's download where you can see it

While np fetches the ranking model, the status strip shows the same line Settings does, with its byte count, and the
line disappears when the fetch ends. This shares its polling with issue #33, which is about the download bar starting
late and being erased by a failed read. #33 should be fixed first, or both shipped together, so the indicator does not
inherit that bug.

### 5. What the reranker changed, in one sentence

The rows now show the model's score and how far each row moved. The remaining gap is the summary at the foot of the
list (*top 3 reordered by the ranking model*), which says that something happened but not what. Proposed: name the
largest move ("*field-log/2026-11-15.md* moved from #3 to #1"), and add a **show the search's own order** toggle that
puts the list back as retrieval ranked it, so the reorder can be compared directly.

## Not proposed

- **A rich-text (WYSIWYG) editor.** Jott's notes are plain markdown files that other tools also read, and conflict
  detection compares bytes. An editor that rewrites the markup it displays would raise false conflicts and change
  files nobody edited. The faded-marker styling stays the answer to "readable".
- **Autocompletion of words or sentences.** It needs a model and adds latency to every keystroke, and nothing in the
  issue asks for it beyond "simple".

## Order, if all of it is wanted

1. Link autocompletion.
2. The editing helpers (Ctrl+Enter, clickable checkboxes, paste-as-link).
3. Fewer steps to start writing.
4. The reranker download indicator, together with #33.
5. The reranker summary.

Each step is its own branch and release. Renumbering lists is last within step 2, because it is the only helper that
edits lines the person did not touch.

## Answers (the issue's owner, on review)

- **+ note keeps its name dialog**, with a suggested name already filled in and selected, so Enter accepts it and
  typing replaces it. The rename-on-first-save idea in proposal 3 is dropped.
- **Link completion starts on `[[`**, and on the other places a link is being typed: `](` after link text, and
  `[` followed by a letter is *not* a trigger (it would open on every checkbox and footnote). Either way Jott writes
  a standard markdown link.
- **Everything in this design ships together**: no release until all five proposals are done. The white stripe
  waits for a screenshot.
