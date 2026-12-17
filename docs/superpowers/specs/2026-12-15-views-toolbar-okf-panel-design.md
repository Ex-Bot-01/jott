# Views, a toolbar and the OKF panel — design

Decided with the user on 2026-12-15, after comparing Jott with Obsidian. The verdict on the editor was that it is
"strange to handle": no toolbar at the top where everything can be adjusted, no way to see the raw markdown, and no
way to see the rendered note beside it. The rule above everything else: **no new file format**. A note is plain
markdown; the only metadata Jott ever writes is OKF v0.3 frontmatter, and only when the person makes a note an OKF
concept.

## What changes

### Five views of one buffer

| View | What is drawn | Editable |
|---|---|---|
| **Source** | The raw markdown, monospace, colour only, line numbers (optional) | yes |
| **Styled** | Markdown that reads like its rendering, markers faded — the editor Jott had | yes |
| **Live preview** (default) | Like Styled, with `**`, `_`, `` ` ``, `~~`, heading `#` and link syntax hidden except on the lines the selection touches; task boxes are checkboxes | yes |
| **Split** | Source on the left, the rendered note on the right, a draggable divider, scrolled together both ways | left |
| **Reading** | The rendered note | ticking tasks only |

- One CodeMirror buffer exists in every view and is only hidden in Reading. Saving, the mirror, conflict detection
  and undo never depend on what is drawn; a view change reconfigures one compartment.
- The switcher sits in the top bar; **Ctrl+Shift+E** toggles Reading and back (Ctrl+E stays inline code, as before);
  every view is also a palette command. The choice is remembered per app (`jott.editor.mode`), set in
  Settings → Editor.
- Split scroll sync: every top-level block in the rendered note carries the source line it starts on (`data-line`);
  positions between blocks are interpolated (`scrollSync.ts`). Double-clicking a rendered block puts the caret on
  its line. Obsidian has no scroll sync between source and reading panes; this is deliberately better.

### The renderer is in Rust

`jott-core/src/render.rs`: `pulldown-cmark` (CommonMark, GFM tables, footnotes, task lists, strikethrough, wikilinks
read only) then `ammonia` with an allow-list. The window's CSP is unchanged:

- no scripts, styles, event handlers, frames, forms or images survive; ids are prefixed `fn-`;
- images become links labelled with their alt text (`img-src 'self'` would block them, and a remote one should not be
  fetched because a note was opened);
- the frontmatter is not rendered — the OKF panel shows it;
- `Preview.svelte` is the one `{@html}` in the window, pinned by `csp.test.ts`. A click on a link never navigates the
  webview: another note opens in Jott, `http(s)`/`mailto` opens outside, anything else does nothing, and a path
  that climbs out of the folder is refused (`noteLinks.ts`, OKF §6 resolution).

### A toolbar at the top

Undo/redo · paragraph/heading 1–6 · Bold · Italic · Strikethrough · Inline code · Link · Bulleted · Numbered · Task ·
Quote · Code block · Table · Footnote · Rule. Only syntax OKF v0.3 §4.2 names (CommonMark, GFM tables and footnotes),
plus task lists and strikethrough, which degrade to readable text. No callouts, highlights, comments or embeds. On by
default, hideable (palette, Settings). The selection bubble stays. New block edits live in `markdownInsert.ts`
(pure, tested) beside `markdownEdit.ts`.

### The OKF panel

- A plain note shows nothing. **Make OKF concept…** (note menu, palette) opens a form — type (required), title
  (from the first `# ` heading), description, tags, status, resource — and core prepends frontmatter. The body is not
  changed by one byte. With the person's OKF name known, `generated: { by: "human:<name>", at }` says they wrote it.
- A concept shows one row: type, title, trust tier (unverified / machine-checked / reviewed by a person, from
  *current* verifications only, §5.3), "reviewed before the last change", stale, and problems from core's check.
  **Edit fields** edits the six keys; **Mark reviewed** adds `verified: human:<name>` (the existing `okf::verify`).
- Edits change only the lines of the keys they name, keep every key Jott does not know and comments, never
  re-serialise untouched values (§4), quote values YAML would misread (`"0.3"`, `yes`, `a: b`), and keep CRLF
  (`chat/okf_fields.rs`). Each answers text; the editor applies the difference as one change, so undo and save work
  as for typing.
- After the person edits a concept and it is saved, the panel **offers** — never does — to record them in
  `generated` ("Record" / "Not now"). Decided by the user: one click, never silent.
- The OKF name lives in Settings → Editor, shared with Convert to OKF (`jott.okfReviewer`), never guessed.

### One OKF button (amended 2026-12-15, by the user's choice of all seven improvements)

The *OKF* button in the top bar opens a menu; the note menu no longer has a Make OKF entry.

- **OKF fields…**: the form above. On a concept it edits the fields. *Suggest with AI* sends the note to the chat model
  (the confirmation names the host) and fills only fields that are still empty. *Turn the [[wikilinks]] into standard
  links* writes `[[x]]` as standard Markdown links (`chat/okf.rs` `convert_wikilinks`, the same resolution as the editor's links);
  ambiguous names are left as they are and listed. The panel offers the same conversion for a concept.
- **Restructure with AI…**: the Convert to OKF review. *Accept* needs *I have read…*; recording a review is a
  **separate, optional** tick that then asks for the id (`okf_accept`, reviewer `null` = nothing recorded). The
  original's line endings are kept.
- **Check result**: the panel's chip (`okf-check`, `data-level` ok/warning/error) opens the findings of core's check.
- **OKF bundle…** (`OkfBundleDialog`): lists bundles (`okf/bundle.rs`: a folder whose `index.md` has `okf_version`),
  creates one in a **subfolder** (default `knowledge`; the vault root is refused, see below), writes `index.md` and
  `log.md`, checks the whole bundle like the official `validate.py` and regenerates indexes that carry the
  `<!-- okf-convert:generated-index -->` marker. Hand-written index files are kept.
- **Import as OKF…** (`OkfImportDialog`, `okf/extract.rs`, `okf/import.rs`): Markdown, text, HTML and URLs, DOCX,
  PPTX, XLSX and text PDFs are read **on this machine** (no OCR, no conversion service). Then the person confirms the
  named host, and the chat model answers JSON concepts in parts of at most 24,000 characters. Jott writes the
  frontmatter, `sources`, footnote definitions and `generated: { by: "jott/<model>" }` itself, and checks every number
  and code span against the cited document (*unsupported* items). The person edits, unticks and renames. *Import*
  writes **new files only**, copies local originals to `references/originals/`, appends to `log.md` and refreshes the
  indexes. Nothing is marked reviewed.

A bundle written this way passes `validate.py --strict` (checked 2026-12-15: "4 files checked: 0 errors, 0 warnings,
0 info").

## Amended decisions

- 2026-11-10 design §3 non-goals "WYSIWYG editing, live preview rendering, or a reading view": replaced by the views
  above. The file stays the only truth; nothing is round-tripped through a rich-text model.
- 2026-11-17 format bar: "markers stay visible and faded" is now the Styled view; Live preview hides them by the
  user's choice, using decorations only, so the bytes and selection maths are unchanged. "Rendered preview" is no
  longer a non-goal.
- 2026-11-15 window asks: "split views" — one note, two views of it, is now in. Tabs and several open notes remain
  out of scope for this milestone.

## Not in this milestone

Tabs and split panes of different notes, outline/backlinks sidebar, rename rewriting links, slash commands, hover
previews, images drawn inline (needs a deliberate `img-src` change). Import does no OCR, drops HTML images, and shows
spreadsheet dates as the numbers Excel stores.

## Risk settled: np's `INDEX.md`

np writes `INDEX.md` at the folder root; on Windows that is the same file as OKF's reserved `index.md`. Bundles
therefore live in a subfolder: `init_bundle` refuses the vault root, so np and a bundle never share an index file.
