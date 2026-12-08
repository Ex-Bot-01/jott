# Jott 0.4.0 — every endpoint in one place, a chat that can do the work, and Convert to OKF

Settings has one place for every model server, with one token for all of them or one each. An embedding server you set
up is now also an embedding server in use. The chat can create and edit notes — after you allow each change — and
never looks idle while it works. A new **OKF** button rewrites the open note in the Open Knowledge Format, and every
note in the tree says whether it is embedded.

Design: `docs/superpowers/specs/2026-12-08-endpoints-chat-writes-okf-design.md`.

## What you'll see

### Settings → Endpoints

- **The chat model, the embedding server and the ranking server in one section**, each with its address, model and a
  *Test* button. *Same as chat* copies the chat address, for gateways that serve every model under one address.
- **API tokens: one token for all endpoints, or a separate token for each.** Tokens stay in Windows Credential Manager
  (`shared-endpoint` under Jott for the shared one); the choice is in `%APPDATA%\jott\endpoints.json`.
- **Save uses the embedding server.** *Use this server to embed notes* is a checkbox beside the server, not a second
  button somewhere else. Saving switches note-processor to it, and the section asks right there whether this folder's
  notes may go to the server, naming it and where it is.
- **A larger Settings window, one section at a time**: Endpoints, Search (with reranking), Local models, Chat,
  Versions, About.

### The chat

- **It can create notes, add to them and edit them.** Each change is shown in the chat with the text it adds and the
  text it replaces, and nothing is written until you press **Allow**. **Allow all in this chat** lasts until *New
  chat*. Settings → Chat can switch to *make changes without asking* or *never change notes*. If you type in a note
  while the question is open, your typing is kept; closing the chat panel stops the answer.
- **It keeps your text.** Asked to sort a note into others, it leaves the original as it is unless you say otherwise.
- **Long notes are read to the end**, in parts, instead of being cut at 12,000 characters.
- **It may take more steps**: 24 by default instead of 6, adjustable in Settings → Chat.
- **You can see it working**: a spinner beside *Chat*, the tool that is running with a clock, and *Thinking · 12 s*
  between tools. The steps stay open while it works. Notes it changed are listed under the answer, and the tree and
  the open note update.

### Convert to OKF — reviewed by you

- **An OKF button beside the chat button** for the open note. It names the model and the server the note goes to and
  sends nothing until you press **Convert**.
- **You review it before anything changes.** The original is on the left, with every line the new version lost marked;
  the new version is on the right, and you can edit it. Jott also checks it the way OKF's own validator does — valid
  YAML, a `type`, tags as a list, links that are links — and says what to fix.
- **Only your review makes it trustworthy.** Accepting needs you to confirm that you checked it and to give your reviewer
  id. Jott then adds `verified: { by: "human:<you>", … }`, which is what marks a note as reviewed by a person in OKF.
  The model can never write that itself, and Jott never guesses your id from the computer. **Accept and replace** or
  **Accept as a copy**; cancelling changes nothing.
- **Made for small models**: the model gets the few OKF rules that matter for one note and a worked example. Jott does
  the rest itself, following OKF's official `okf-generate` skill: it writes `generated`, keeps the note's own keys and
  earlier reviews, and resolves `[[wikilinks]]` into links relative to the note.

### Markers on every note

- **Every note shows whether it is embedded**, right beside its name: a green dot (found by meaning and by words), a
  half ring (found by words only), a hollow ring (not indexed yet) or `!` (refused). The open note's state is in the
  top bar too.

## Fixed

- **"Meaning search is off: the embedding model is not downloaded yet"** appeared although an embedding server was set
  up. The server had been saved but never switched on; the card now says exactly that and offers **Use it for this
  folder**. With a server in use, it gives no download advice.
- **"Needs your answer"** stayed at the foot of the sidebar. It now says what is needed — *Allow the embedding server*,
  *Embedding server not in use*, *Meaning search off* — and the status popover has the button that does it. It goes
  away once vectors are written.
- The model dot calls an embedding server an **embedding server**, not *another provider*.

## Not yet tried on Windows

Everything above was built and checked in the automated tests and the browser harness, against a stand-in for
note-processor and fake model servers. It has not been tried in the installed Windows app or against a real gateway
yet. `docs/testing-on-windows.md` §2b-zp is the sheet for that check.