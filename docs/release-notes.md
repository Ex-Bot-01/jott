# Jott 0.5.0 — five editor views, inline vault images & image search, backlinks & safe relinking, Today, and OKF bundles

Jott 0.5.0 upgrades everyday writing, connected-note navigation, image workflows, and structured knowledge curation on top of `np 0.10.0`.

## What you'll see

### Vault images: drag & drop, inline preview, and explicit image search

- **Drag-and-drop and clipboard paste (`Ctrl+V`)**: drop `PNG`, `JPEG`, `GIF` or `WebP` images from Explorer or paste screenshots directly into a note. External images are byte-signature-checked, deduplicated by SHA-256 into `assets/` at the vault root, and inserted as relative Markdown links (`![alt](assets/…)`). Dragging an existing image or note from the sidebar tree links it in place without duplicating it.
- **Inline image rendering in Split, Reading, and Live preview**: vault-local raster images render inline via `PathGuard`-checked `blob:` URLs (`img-src 'self' blob:`), keeping remote `http(s)` URLs and inline SVGs blocked.
- **Explicit Images & `#Tags` search in `Ctrl+P`**: filter search by **All | Notes | Images | #Tags** (or prefix with `image:` / `#tag`). Image search matches filenames, folders, and `![alt]` captions immediately and combines with `np`'s per-image semantic vectors (`kind: "image"`) when vision embeddings are available, with live thumbnails and a side-by-side image viewer.
- **Graceful image skipping during text-only embedding**: when the active embedding model or server does not embed images, `np` embeds the note's text normally and skips the images without failing the note; the status popover reports the skipped count calmly.

### Connected notes: Backlinks & safe Rename / Move link rewriting

- **Backlinks & unresolved links (`links.list`)**: a collapsible footer on the open note lists incoming backlinks with line context and any unresolved/broken links in the note, backed by `np`'s `links.list` (with a live local fallback before first scan).
- **Safe link rewriting on Rename and Move**: renaming or moving a note or folder (via menu or sidebar drag-and-drop) previews incoming and outgoing relative/wikilink updates while preserving CRLF/LF. Choose **Update all** for unambiguous links or **Review one by one** — ambiguous bare basenames are never guessed automatically.

### Editor views, navigation & Daily Loop (`Today`)

- **Five views of one buffer**: **Source**, **Styled**, **Live preview** (default, hiding Markdown markers, `[[wikilink]]` brackets, and `^t-…` task anchors off the active line), **Split** (with two-way scroll sync), and **Reading** (`Ctrl+Shift+E`), plus a hideable formatting toolbar.
- **In-note Find (`Ctrl+F`) & safe `Escape`**: `Ctrl+F` opens an in-note search bar with match counts and `Enter`/`Shift+Enter` stepping (`Ctrl+P` / `Ctrl+Shift+F` searches the vault). Pressing `Escape` dismisses overlays one at a time and never closes your open note (`Ctrl+W` closes it).
- **Back/Forward, Outline, `Ctrl+Click` & Pinned Reference**: step through visited notes with `Alt+Left` / `Alt+Right` (or top-bar arrows), jump to headings from the **Outline** menu, follow links in the editor with `Ctrl+Click`, and pin a reference note or image side-by-side.
- **Today (`Ctrl+Shift+T`) & tree management**: open **Today** from the sidebar, empty state, or `Ctrl+Shift+T` for carried-over daily tasks and *Finish day with AI…*, sort the sidebar tree by **Name** or **Last modified**, drag items into folders, and reveal files in Explorer (*Show in folder*).

### OKF v0.3 panel, bundles & local document import

- **OKF fields panel**: view and edit OKF frontmatter (`type`, `title`, `description`, `tags`, `status`, `resource`), check validity, convert `[[wikilinks]]` to standard relative Markdown links, and record `verified: human:<id>` reviews.
- **OKF bundles & Import as OKF**: initialize and check OKF bundles in subfolders, and locally extract `DOCX`, `PPTX`, `XLSX`, text `PDF`, `HTML`, `Markdown`, and URLs into grounded, human-reviewed OKF concepts.
