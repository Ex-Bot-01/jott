# Jott 0.6.0 — OKF bundle filing, subfolder clustering, and archived originals

Jott 0.6.0 connects fast note-taking with structured OKF v0.3 knowledge bases: converted notes can now be routed directly into topic subfolders of an OKF bundle, merged into existing concepts, and archived with full provenance while keeping search and backlinks clean.

## What you'll see

### Convert & file directly into OKF bundle subfolders

- **Bundle-aware routing (`Restructure with AI…`)**: when converting the open note, Jott passes existing bundle subfolders, OKF `type` values, concept summaries, and top `np` hybrid/semantic neighbours to your configured chat model so it suggests a clean destination subfolder path (such as `meetings/call-with-anna.md` or `projects/data-platform.md`) inside your bundle (`knowledge/` by default, initialised automatically with `index.md` and `log.md` if needed).
- **Destination bar & safe concept merging**: the review dialog shows an editable **Bundle** and **Path in bundle** bar above **Accept & file into `<bundle>/`** (alongside **Replace in place** and **Accept as a copy**). When a conversion targets an existing concept in the bundle, Jott highlights the merge, asks for explicit confirmation before overwriting, and preserves prior `verified` events as pre-change history per OKF v0.3 §5.3.
- **Automatic sub-index and `log.md` updates**: filing or merging updates `<bundle>/log.md` and regenerates managed `index.md` catalogues across nested topic folders.

### Batch loose-note clustering (`Cluster notes into bundle…`)

- **Cluster multiple jottings at once**: open **OKF → Cluster notes into bundle…** (or run it from `Ctrl+P` commands) to group loose Markdown notes outside bundles into coherent topic subfolders and shared concepts with `[^source_id]` footnotes and token/number grounding checks.
- **Daily task protection**: today's active `daily/YYYY-MM-DD.md` task sheet stays unticked by default so live checklists are not archived mid-day unless explicitly selected, and notes not cited by any accepted concept are left untouched.

### OKF-native raw source archiving & automatic link rewriting

- **No duplicate `np` search hits or `^t-…` tasks**: when `Archive original` is ticked, raw Markdown notes move into `<bundle>/references/originals/<slug>.md.txt` and are cited in frontmatter `sources:` (`resource: "/references/originals/…"`). Because archived originals are `.txt` assets rather than `.md` notes, `np` never double-indexes them or double-counts task anchors, and strict OKF bundle checks pass cleanly.
- **Quiet sidebar tree + one-click provenance**: `references/originals/` stays hidden in the sidebar tree by default (toggleable anytime from the folder menu or Command Palette), while every concept's OKF bar shows clickable `source: …` chips that open the archived original read-only in Jott.
- **Vault-wide link rewriting**: filing or batch-clustering automatically rewrites unambiguous incoming `[[wikilinks]]` and Markdown links across the vault to the new concept path (surfacing any ambiguous bare basenames for one-by-one review) and retargets outgoing relative links and `assets/` images for the new folder depth.
