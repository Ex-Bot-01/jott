# The daily loop, round 1: today's tasks without an LLM — design

Jott opens on a list of what is still open, carried over from the notes. Each day has its own dated file, and ticking
a box writes the tick into the note it belongs to. This round is the part of the "second brain" that works without
a language model. Cleaning notes up, generating tomorrow's list, the triage screen for an imported vault, and the
backlog are later rounds, built on what this round writes.

## Intent and the why

What was asked for: open the app and see today's todos as checkboxes, generated from the notes. Start a note that
already carries today's date. Old tasks follow to the next day unless they were ticked. Tasks can have subtasks.

Who writes what follows note-processor's ADR 0011 ("np stays an indexer"). np 0.9.0 reads every task with its ID
(`^t-xxxx`), its nesting and its note's date, and answers `items.list`. Jott writes the daily files, the
`np:todo` fence and the IDs. np never changes a note, and Jott never edits note-processor.

## The vault, as this round leaves it

```text
daily/2026-11-30.md              today's file: date, heading, the fence, room for notes
daily/2026-11-30-customer-call.md  further notes of the same day
```

Today's file, as Jott creates it (LF line endings):

```markdown
---
date: 2026-11-30
---
# Monday, 30 November 2026

## Today
<!-- np:todo:start -->
- [ ] Send offer ^t-7f3a
  - [ ] Check prices ^t-k2m9x1
<!-- np:todo:end -->

## Notes

```

## Opening today

`open_today(today)` takes the window's local date: the day a person means is the day on their own clock.

1. If `daily/<today>.md` exists, it is returned untouched. No scan and no write.
2. Otherwise np rescans first, so a note saved a moment ago counts. A refused or locked scan does not stop the day,
   because np still answers from what it stored. Then Jott asks `items.list` for everything.
3. **The day to carry from** is the newest date before today that has a daily note (`daily/<date>.md` or
   `daily/<date>-*.md`) whose date is written in it, either frontmatter or filename. An mtime day is a guess and
   never counts.
4. **What is carried** (ruled: every daily note of that day): the open items of every such note. Reading order is
   the main file first, then the others by name, each top to bottom. A child whose parent is carried stays under it.
   A child whose parent is done moves up to the nearest carried ancestor's depth. Duplicates by anchor are dropped.
5. **IDs.** A carried task without an ID gets `t-` plus 6 random base-36 characters, unique against every anchor np
   knows. Ruled: **the ID is also written onto the original line**, so the original and the copy are one task to np.
   - Before writing, Jott checks that the line still says what np reported (marker and anchor stripped).
   - The ID is appended before the line ending, CRLF kept.
   - If the line no longer says what np reported, its bytes stay as they are and the task is carried untagged as a
     new one. Jott never guesses which line was meant.
   - Each source note gets one write per open, through the same path as a save, so the ingest queue sees it.
6. Today's file is created from the template. On the first day ever, the fence is empty.

The answer says what happened: `rel`, `created`, `carriedFrom`, `carried`, `tagged` and `untagged`.

## Further notes of the day

`new_day_note(today, title?)` creates `daily/<today>-<slug>.md`, or `daily/<today>-<n>.md` without a title. The file
starts with `date:` frontmatter and a `# <title> — <weekday, d Month yyyy>` heading. np's date rule reads both.

## Ticking

`set_task_done(rel, line, text, done)` flips `[ ]` ↔ `[x]` in place.
- If the line is not a checkbox, or no longer says `text`, the request is refused as `changedOnDisk` and nothing is
  written: the box on that line may belong to a different task now.
- An unchanged box writes nothing.
- If the note is open in the editor with unsaved changes, the window refuses before asking ("save first").

## The start page

- **Today** lists the fence of today's file, as checkboxes with their subtasks. A task's age ("open since") is the
  earliest date its anchor appears in `items.list`. Nothing about it is written into the text.
- **Also open** (collapsed) lists open tasks from the last N days (default 14, a local setting), leaving out today's
  daily files. Tasks are deduplicated by anchor, keeping the newest.
- Buttons: **Open today's note** and **New note for today**. The page replaces the "Nothing is open" empty state.
  It is also reachable from the sidebar and with **Ctrl+T**.
- With an np older than 0.9.0, `items.list` is missing. The page then says np needs 0.9.0 (`npTooOld`) instead of
  showing an empty list.

## Not in this round

- Finish day.
- The LLM endpoint.
- Cleaned copies in `processed/`.
- Triage of an imported vault.
- The backlog of tasks that fell out of the window.
- Tasks mentioned as done in prose.

These come in later rounds, from note-processor's `docs/design-m3-daily-loop.md`.

## Tests

- **Pure functions** (`daily.rs` unit tests): the day heading, the last day, the carry rules, ID minting, the
  line-tag and tick edits with CRLF.
- **The session against fake np** (`tests/daily.rs`): carrying and tagging, a moved line, the first day, an np that
  is too old, ticking with a refusal, and naming further notes.
- **Against a real np 0.9.0**, when `JOTT_REAL_NP` names one: the carried tasks and their originals share anchors
  in np's own index.
- **The window:** pure helpers in `src/lib/today.ts`, and the page in the UI harness.
