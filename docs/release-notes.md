# Jott 0.0.34 — Jott opens on what is left to do today

Notes collect tasks — `- [ ] send the offer` in a meeting note, a subtask under it, something half-done from Friday —
and until now they stayed wherever they were written. This release makes them the first thing Jott shows. Open a
folder and the pane is **Today**: the tasks still open from your last day, carried into a new daily note, as
checkboxes you can tick. A tick goes into the note the task is written in. No language model is involved yet. This is
the part of the daily loop that works without one, and the later parts (cleaning notes up, proposing tomorrow's list)
are built on what it writes.

The np inside Jott is now **0.9.0**, which reads every task with its ID, its nesting and its note's date.

## What you'll see

- **Today, as the start page.** With a folder open and no note on screen, the pane shows today's date and today's
  tasks, subtasks folded under their parents, with *0 of 4 done* beside the heading. **today** in the sidebar and
  **Ctrl+T** bring it back from any note.
- **A daily note that is already dated.** The first visit of the day creates `daily/YYYY-MM-DD.md` with the date in
  its frontmatter, a heading (*Monday, 30 November 2026*), a **Today** section holding the tasks, and an empty
  **Notes** section. **Open today's note** opens it. **New note for today** makes a further note for the same day
  (`daily/2026-11-30-customer-call.md` with a title, `…-2.md` without one), dated the same way.
- **Unfinished tasks follow you.** Every task still open in **every daily note of the last day you wrote one** comes
  over, in reading order: the main note first, then the others by name. A ticked task stays behind. A subtask whose
  parent was ticked moves up a level instead of being lost. The page says how many came over and from which day.
- **One task, one ID.** A carried task gets a short visible ID at the end of its line (`^t-k2m9x1`), and the **same ID
  is written onto the original line**, so the copy in today's note and the line it came from are one task to
  note-processor. Nothing else on that line changes, CRLF included. If the original line no longer says what np last
  read, Jott leaves it alone and carries the task as a new one. It never guesses which line was meant.
- **How long it has been open.** A task that has been carried for days says *open 5 days*, counted from the first day
  its ID appears in any note. That count lives on the page and is never written into a note.
- **Also open**, folded under the list: open tasks from other notes in the last 14 days. A task carried under the same
  ID shows once, and a task already on today's list is not shown again. **Look back** sets the number of days, and
  the window remembers it.

## What it refuses

- **A tick on a line that moved.** The box sends what np read for that line. If the note now says something else
  there, nothing is written, the page says *line 6 of … no longer says "…"*, and the box is put back.
- **A tick while you are typing in that note.** It cannot happen: the start page only shows while no note is open.
- **A task list from an np that cannot give one.** With an np older than 0.9.0 the page says *The task list needs
  note-processor 0.9.0 or newer* instead of showing an empty list that looks like nothing is open.

## What I measured before shipping it

- `cargo test` in `jott-core`: 426 tests across 31 binaries, including a new `tests/daily.rs`. Its last case runs a
  **real np** when `JOTT_REAL_NP` names one, and it passed on Windows against this release's own np 0.9.0 asset,
  fetched and hash-checked by `scripts/fetch-np.ps1`. That case scans a vault with a day of notes, opens the next day,
  rescans, and asks np what it stored: the three carried tasks in today's note, the subtask at depth 1 under its
  parent's line, and every carried ID present twice (in today's note and on its original line).
- The fake-np cases pin what np cannot show: a line that moved keeps its bytes, the first day ever gets an empty list,
  an np without `items.list` is *too old* rather than *gone*, and a tick on a heading is refused without writing.
- The page itself was checked in the browser harness (`npm run ui`), and a new window test ticks a subtask through
  core and checks that a refused tick puts the box back.

**Not measured here, and I am not claiming it:** nobody has used this through a working week yet, and no Windows
machine has run the installer. `docs/testing-on-windows.md` §2b-zk is the sheet for that.

## What this release deliberately does not claim

- **No AI yet.** Nothing is cleaned up, summarised or proposed. "Finish day", the language-model settings, cleaned
  copies kept beside the originals, and reading "done" out of a sentence are later rounds:
  `docs/superpowers/specs/2026-11-30-daily-loop-design.md` says which ones.
- **No triage of an imported vault and no backlog.** Tasks older than the window are still in their notes and still in
  np's index. They are just not on this page yet.
- **The np floor stays 0.5.1.** Search, indexing and reranking work as before on an older np. Only the task list
  needs 0.9.0, and Jott detects it from what np says it can answer.
- **No timing claim for the first scan.** np 0.9.0 re-reads every note once after the upgrade, and note-processor has
  not measured what that costs on a large folder.

## Numbers

459 Rust tests (426 in `jott-core` across 31 binaries, 33 in `jott-history`), with
`cargo clippy --all-targets -- -D warnings` clean on both crates. 550 front-end tests pass, and `vite build` is
clean. The smoke suite also stopped leaking windows between tests: each test now unmounts the one before it, which had
been letting an old download poll leak into later tests' counts.

## Upgrading

Install over 0.0.33. The first scan re-reads every note once (np's parse version moved), which is what gives existing
tasks their nesting and dates. The first folder you open gets a `daily/` folder with today's note in it.

**Going back is not free.** Once np 0.9.0 has opened a folder, the np 0.7.0 inside Jott 0.0.33 refuses that
folder's index as too new (note-processor's v0.9.0 notes say so). Downgrading means the older np builds that folder's
index again from the notes.
