# The daily loop, round 1 — implementation plan

**Goal:** Jott opens on today's tasks. `daily/<today>.md` is created with the last day's open tasks carried into its
`np:todo` fence, and their originals are tagged with the same IDs. Ticking a box on the start page writes the tick
into the note. Further notes for the day start with the date in them.

**Architecture:**
- np 0.9.0 reads, through `items.list` on the pool's reader connection.
- Every decision about a daily file lives in `crates/jott-core/src/daily.rs`. It is pure, takes bytes and items, and
  returns bytes.
- `VaultSession` (`ipc.rs`) does the I/O: scan, ask, write through `files::write_note`, queue an ingest.
- The shell adds four thin commands. The page is `src/lib/Today.svelte`, and its logic lives in `src/lib/today.ts`.

**Spec:** `docs/superpowers/specs/2026-11-30-daily-loop-design.md`

## Global constraints

- Nothing in `note-processor` is edited from here.
- A write changes the one line it was asked about. Everything else keeps its bytes, line endings included, because
  conflict detection compares hashes.
- The window passes its local date, and core never reads the clock for "today".
- An np without `items.list` is `npTooOld`, never an empty list.
- Version bumps touch `apps/shell/Cargo.toml`, `apps/shell/tauri.conf.json` and `apps/shell/Cargo.lock` together.

## Tasks

- [ ] **1. np client:** `NpItem`, `ItemsAnswer` and `items_answer` in `np/outcomes.rs`; `ItemsFilter` and
  `items_list` in `np/methods.rs`; the reader deadline; `pool.items_list`. Tests: `tests/np_methods.rs` (every
  filter key sent, structure kept, missing `items` is a shape fault).
- [ ] **2. `daily.rs`:** day parsing and heading, `last_day`, `carry`, `mint_anchor`, `render_today`,
  `render_day_note`, `day_note_rel`, `tag_line`, `tick`, with unit tests.
- [ ] **3. Session:** `items`, `open_today`, `new_day_note`, `set_task_done`, and `ErrorKind::ChangedOnDisk`.
  Tests: `tests/daily.rs` (fake np, plus a real np when `JOTT_REAL_NP` is set) and the DTO pin in
  `tests/ipc_surface.rs`.
- [ ] **4. Shell and IPC:** the commands `list_items`, `open_today`, `new_day_note` and `set_task_done` (async plus
  `spawn_blocking` where the vault size matters), registered in `generate_handler!`. Types and wrappers go in
  `src/lib/ipc.ts`, fakes in `src/dev/harnessCore.ts`.
- [ ] **5. Start page:** `src/lib/today.ts` (tree from depth and parent line, anchor dedupe, open-since, the window
  setting) with `today.test.ts`; `Today.svelte` in the empty state; a sidebar button; Ctrl+T. Refuse a tick while
  the note has unsaved changes.
- [ ] **6. Pin np 0.9.0,** once its release assets are published: `packaging/np-pin.json`, `resolve.rs`, the fake
  np's identity.
- [ ] **7. Release prep:** the 0.0.34 bump, `docs/release-notes.md`, and a device check in
  `docs/testing-on-windows.md`.

## Verification

- In jott-core: `cargo test`, and `cargo clippy --all-targets -- -D warnings`.
- In the front end: `npm run test` and `npm run build`.
- `npm run ui`, to look at the page with fake data.
- The real-np case of `tests/daily.rs` against a locally built np 0.9.0.
- The device check on the Windows laptop, by its owner.
