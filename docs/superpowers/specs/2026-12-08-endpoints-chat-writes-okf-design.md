# Endpoints in one place, a chat that can write, Convert to OKF, and markers on every note — design

**Status:** built for 0.4.0. Everything below was asked for in one message from the person who uses Jott daily with
external models only (a company gateway serving the chat, embedding and ranking models under one address and token).

## What was asked, and what was found

1. **Settings is too small and hard to read.** Wanted: one place for every endpoint, each with its own API token *or*
   one token for all of them, by choice.
2. **"Meaning search is off: the embedding model is not downloaded yet"** kept showing although an external embedding
   model was set up.
3. **"Needs your answer"** stayed at the foot of the sidebar after *Index now* had run.
4. **The chat could not do a real task** ("sort my free-written `Notes.md` into the right notes, keep the original").
   It looked a few times, stopped, and nothing on screen said it was still working.
5. **Convert to OKF**: a button beside the chat button that sends the open note to the model and rewrites it in the
   [Open Knowledge Format](https://github.com/open-knowledge-format/open-knowledge-format), after the person approves.
6. **A marker beside each file** that says whether it is embedded.

What the person's own machine showed for 2 and 3 (`%APPDATA%\jott\logs\jott.jsonl`, `embed-server.json` and np's
`config.toml`): the embedding server was **saved but never switched on**. No `embeddings.enable` was ever sent, np's
config had no `[embeddings]` section, and *Index now* only ran `scan`. The old row needed a second button, *Use this
server*, that nobody found. With no provider, opening Settings read np's config, found `providerMissing`, and the card
said the local model was not downloaded; the queue's download question (`needsConsent`) set a flag that nothing ever
cleared, which is the "Needs your answer". Both messages were true about np and wrong about what the person had done.

## Decisions

### Settings → Endpoints

- **One section, three endpoints**: the chat model (also used by Convert to OKF), the embedding server and the
  ranking server. Each has an address, a model and a *Test* button; the embedding server also has the width and its
  prefixes. *Same as chat* copies the chat address, because gateways serve all three under one address.
- **API tokens: one for all endpoints, or one each.** The choice is kept in `endpoints.json` in Jott's data folder; the
  tokens stay in the credential store (`shared-endpoint` beside the existing three). `jott_core::llm::Tokens` wraps the
  store and answers every slot with the shared token when that is chosen, so the chat, ranking and embedding code
  never needed to know. Switching back finds each endpoint's own token where it was; nothing is copied or deleted.
- **One Save applies everything, including "use this server".** The checkbox *Use this server to embed notes* is ticked
  by default for a server that was never set up. Saving with it ticked calls `embeddings.enable` with the server; the
  section then asks, right there, whether this folder's notes may go to the host, naming it and where it is. The
  per-folder rule from 0.3.0 stands; only the hidden second button is gone.
- **The dialog is larger and shows one section at a time** (Endpoints, Search, Local models, Chat, Versions, About).
  Reranking moved into Search; the np embedding readout moved into Local models. Settings → Chat now holds only how the
  chat behaves.

### The two wrong messages

- `settings_gap` treats `openai-compatible` with a model as `Ready`: Jott writes that provider itself, so it is not a
  stranger's choice to stay silent about.
- When a server is saved but not in use, the card says so — naming the model, the host and where it is — and offers
  **Use it for this folder** (switch on and allow, in one press, after that sentence). While a server is in use, the card
  gives no download advice at all.
- "Needs your answer" is replaced by what is needed, decided in `needFor` (`statusItem.ts`): *Allow the embedding
  server*, *Embedding server not in use*, *Set up the embedding server* or *Meaning search off*. The status popover says
  the sentence and has the button. The download question is cleared when vectors are written or the server is used.
- The model dot has its own state for the server (*embedding server*) instead of *another provider*.

### The chat works, and shows that it works

- **Writing tools**: `create_note`, `append_to_note`, `edit_note` (one exact passage, found once) and `write_note`
  (whole note). Paths are guarded like every other write, must be Markdown, and get `.md` when the model leaves it off.
  A passage copied with `\n` still matches a note written with `\r\n`. The note is read again when the change is
  written: if it changed while the person was being asked, an addition or a passage edit is applied to the note as it
  is now, and a whole rewrite or a new note is not written at all.
- **Settings → Chat → Changes to notes**: *Ask me before each change* (default), *Make changes without asking*, or
  *Never change notes*. With *ask*, the change is planned first and shown in the chat as a card with the text it adds
  and the text it replaces; nothing is written until **Allow**. **Allow all in this chat** lasts until *New chat* or
  another folder. **Decline** tells the model not to try again. Stop answers every open question with no, and so does
  closing the chat panel, which stops the answer: a change must never wait on a card nobody can see.
- The system prompt says to keep the person's text, to leave a source note as it is when sorting it into others unless
  told otherwise, and to prefer appending and editing to rewriting.
- **Long notes are read in parts**: `read_note` takes `offset` and answers `next_offset` and `total_characters`, so a
  45,000-character `Notes.md` is no longer cut at 12,000.
- **Most steps per answer** is a setting (default 24, was a fixed 6), and the notice at the limit says where to raise it.
- **The panel never looks idle while it works**: a spinner in the header, and under the answer either the running tool
  with its clock or *Thinking · 12 s* between tools. The steps list stays open while the answer is written. Text after a
  tool starts a new paragraph. Notes the model wrote are listed under *Changed:*, and the tree and an open editor reload
  (the model's writes are Jott's own, so the watcher never reports them; the chat sends `changed` itself).

### Convert to OKF

- **An OKF button beside the chat button** for any note Jott may write. It saves unsaved typing first (and refuses
  while the note is in conflict with the disk), then asks: *Jott sends the text of {note} to {model} at {host}
  ({where})…* Nothing leaves before **Convert**.
- **The prompt is not the spec, and not the official skill.** SPEC.md is about 10,000 tokens, and the project's
  `okf-generate` skill is a 2,500-word playbook for agents building whole bundles from data catalogs (BigQuery, dbt,
  attested computations, `index.md` / `log.md`, a Python validator). The people using this run small models, which do
  worse with long, mostly irrelevant instructions and need the room for the note. The model gets the rules that matter
  for one concept (frontmatter syntax, `type` required, `title` / `description` / `tags` / `status`, quoting) and one
  worked example.
- **The skill's rules that need no judgement are kept in code** (`chat/okf.rs`):
  - `generated: { by: "jott/<model>", at: "<now>" }` is written by Jott (`<tool>/<model>`, RFC 3339), not the model;
  - frontmatter keys the original had and the model dropped are put back, and so is its `verified` history;
  - a `verified` the model writes is removed — "do not claim a verification that did not occur";
  - `[[wikilinks]]` (the model is told to leave them alone) are resolved against the folder's files and written as
    standard links relative to the note, percent-encoded; one that matches several files is left for the person;
  - `check()` does what the skill's `validate.py` does for one file, without Python: the frontmatter is present,
    closed, parses as a YAML mapping (`yaml-rust2`), has no duplicate keys and a non-empty text `type`; `tags` is a
    list and `status` one OKF knows; no wikilink is left. Errors block accepting; warnings are shown.
- **Only a person makes a note trustworthy.** OKF separates who *wrote* a concept (`generated`) from who *confirmed* it
  (`verified`); a note counts as human-reviewed only with a `verified` event by `human:<id>` at or after
  `generated.at`. So the conversion ends in a review, not a save:
  - the original on the left, with every line whose words the new version no longer has marked (small models drop
    content when asked to keep it); the new version on the right, **editable**, with *Undo my edits*;
  - **Accept** needs the person to tick *I have read the new version and checked it against the original* and to give
    their reviewer id. The id is never guessed from the login name or git config (the skill forbids that); what the
    person typed is remembered for next time;
  - Accept adds `verified: { by: "human:<id>", at: "<now>" }` (joined to any earlier events in whichever shape they
    were written) and saves: **Accept and replace** or **Accept as a copy** (`<name> (OKF).md`). Replace is refused if
    the note changed during the review. Cancel, a stray click or Escape never throws a review with edits away.
  - The dialog also warns when the server cut the answer short (`finish_reason: length`), when the body lost more than
    a fifth of its words, and, before sending, when a note is over 3,000 words.

### Markers on every note

- Every note in the tree carries its marker beside the name, not only notes that are owed work: a full green dot
  (*embedded · found by meaning and by words*), a half ring (*not embedded · found by words only*), a hollow ring (*not
  indexed yet*) and `!` for a refusal. The status popover's key draws the same discs. The open note's state is also a
  small chip in the top bar.

## Not built

- Moving, renaming or deleting notes from the chat. Creating, adding and editing covered the task that was asked for.
- A line-level diff in the chat's approval card. The OKF review marks what the new version lost, which is the question
  that matters there.
- Converting a whole folder to an OKF bundle (`index.md`, `log.md`). That is what the official `okf-generate` skill is
  for; it needs a capable agent model, and the chat could follow it once somebody runs one.
- The chat writing `verified` for a note it changed: only the OKF review's Accept does.

## Checked

- Core: `cargo test -p jott-core` — the new chat-loop tests drive the writing tools, approvals (allow, decline, allow
  all), paged reading and the OKF round trip through the fake model server. The run has no new failures against the
  148 that fail on this Windows box without Python (the fake np is a Python script).
- Window: `npx vitest run` — 684 tests, including smoke tests for the Endpoints section (per-endpoint and shared
  tokens, using the embedding server on Save, the folder question), the server offer on the card, the chat's spinner,
  approval card and changed notes, closing the panel mid-answer, and the OKF review from button to Accept (needing
  the confirmation and a typed reviewer id).
- Core also checks the OKF rules: the YAML check, wikilink resolution, a model's forged `verified` removed, and the
  person's `verified` joined to earlier events in every shape OKF allows; and that an allowed change never overwrites
  typing done while the person was being asked.
- Seen in the browser harness (`npm run ui`): the tree markers, the top-bar chip and OKF button, the OKF review with a
  dropped line marked and the accepted note carrying `verified: { by: "human:…" }`, and the Endpoints section in both
  token modes.
- An independent code review of the change found four problems, all fixed with tests: an approved change written over
  typing done while the card was open; an approval left waiting after the panel closed; OKF sending the disk text over
  a note in conflict; and a per-endpoint Remove reaching the shared token during an unsaved mode switch.
- **Not yet tried in the installed Windows app** or against the company gateway. `docs/testing-on-windows.md` §2b-zp is
  the sheet for that.
