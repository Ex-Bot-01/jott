# Models by hand, an external embedding model, a search that does not time out, and local tools for the chat — design

**Status:** waiting for review. The questions at the end need an answer before any branch is cut.

## What is asked

1. **Models are downloaded only when the person asks.** Settings gets a *Models* panel with one download button per
   model: the embedding model and the reranker. On first start, Jott says that the embedding model is highly
   recommended and the reranker is optional, and where to get them. Nothing downloads without that button.
2. **An external embedding model** can be connected.
3. **The chat's search stops failing with** "np did not answer search within 60 s and Jott stopped waiting".
4. **Small local tools for the chat model**: the current date and time, how far np has got with the notes, and others
   worth having.

## 1. Models by hand

### What happens today

- **The reranker downloads by itself.** `prepare_reranker` starts `np models fetch` whenever a folder opens with
  reranking switched on, and again when the reranking switch is turned on. Reranking is on by default, so opening a
  folder is enough to start a 636 MB download.
- **The embedding model downloads after a yes.** The consent card's *Allow* switches embeddings on and writes
  `[models] auto_fetch = true`, and np then fetches the model on the next embed. So the download starts as a side
  effect of the next save, not at the moment of the click.

### What changes

- **Settings → Models**, a new section beside *Chat*. One row per model, each showing:
  - the model's name and its size;
  - a state: *not downloaded*, *downloading 41 % (260 of 636 MB)*, *ready*, or *failed: np's words*;
  - one button: **Download**, **Cancel** while downloading, or nothing when ready;
  - for the reranker, the existing *Install from file…* by-hand path, moved here from the search panel.
- **The embedding row's Download is the consent.** It runs `np models fetch <embedding id>` directly. When the fetch
  finishes, it calls the same `embeddings.enable` the consent card calls today, so the first embed already has its
  model and nothing downloads behind the person's back. `auto_fetch` is written `false` and stays `false`.
- **The reranker row's Download** is today's `start_reranker_fetch`, started only from this button.
- **`prepare_reranker` is removed** from opening a folder and from the reranking switch. With reranking on and no
  model, a search runs without reranking (np already does this) and the search panel says: "Reranking needs the
  ranking model. Download it in Settings → Models." The sentence links to that section.
- **The consent card goes**, replaced by the first-start message below. Its facts (which model, which config key) move
  into the embedding row's detail.
- **First start**: a card in the empty window, shown once per installation and remembered in Jott's app config:

  > **Search works better with models.** The embedding model (size from `models.list`) lets search find notes by meaning, not only by
  > their words. It is **highly recommended**. The reranker (≈ 636 MB) puts the best matches first. It is optional.
  > Both run on this computer, and nothing downloads until you choose.
  >
  > [Open Settings → Models]  [Not now]

  *Not now* never asks again. The Models section stays where it is. The sizes come from `models.list`, not from this
  text.
- **The status line** shows a running download ("Downloading the ranking model · 41 %"), the same way it shows an
  indexing run.

### What stays

np's own rules: a search never fetches, a fetch checks the pinned digest, and an interrupted fetch leaves a marker.
Jott only decides *when* a fetch starts.

## 2. An external embedding model

**This cannot be done in Jott alone.** np computes and stores the vectors, and it embeds every query at search time.
Today np parses `embeddings.provider = "openai-compatible"` and refuses it ("names an endpoint provider this build
cannot serve"). If Jott computed the vectors, it would need its own index, so np would no longer be the search engine.

What it takes, in **note-processor**, under ADR 0004 (endpoint candidate and secret hygiene), which already names how
the address and the key travel (`NP_EMBED_BASE_URL`, `NP_EMBED_API_KEY`, never in a file in the repository):

- np's embedder gains an `openai-compatible` provider that calls `POST {base}/embeddings` for passages and queries.
- The model's width and its query/passage prefixes come from config, because they cannot be pinned the way a local
  model is. A width change means a full re-embed, which np already does when the model changes.
- An unreachable endpoint makes a search fall back to keywords, the same way a missing local model does now.

What it takes in **Jott**, once np has it:

- A third row in Settings → Models: *Use an embedding server instead*, with a base URL, a model name and a token. The
  token goes to the system credential store, as the chat's does.
- Jott starts np with the two environment variables set, so neither the address nor the key ever lands in np's config
  file.
- The same consent rule as the chat: before the first note text leaves the computer, Jott names the host and where it
  is (this computer, your network, the internet) and asks once per folder.

**This needs your decision** (question A), because it opens a change in note-processor and touches its ADRs 0003 and
0011.

### Decided

Question A was answered yes. np 0.10.0 has the provider (note-processor ADR 0012), and Jott's half is built like this:

- **The row** asks for the address, the model, the **width** (np needs it, because it is part of the vectors' identity)
  and, under *More*, a query prefix and a passage prefix. **Test** embeds the fixed word `test`, which is not note
  text, and fills in the width from the answer. Settings live in `embed-server.json` in Jott's data folder. The token
  goes to the credential store as `embed-endpoint`.
- **Use this server** calls np's `embeddings.enable` with `provider: "openai-compatible"`, the model, the width and both
  prefixes. It needs np 0.10.0 or newer, read from np's version because no new method announces it. **Stop using it**
  goes back to the local model when its bytes are on disk, and switches embeddings off otherwise. Changing the model,
  the width or a prefix makes np embed every note again, and the row says so before it saves.
- **Per folder, once.** While the server is in use and the open folder is not allowed for its host, Jott embeds
  nothing there and its searches match words only. A card names the host and where it is and asks. *Allow* is
  remembered per folder and host. *Not now* leaves the folder on words until the person allows it in Settings.
- **Jott decides `NP_EMBED_BASE_URL` and `NP_EMBED_API_KEY` for every np it starts.** They are set only while the
  server is in use and the open folder is allowed, and removed otherwise, so a variable left in somebody's shell
  cannot send notes anywhere without the question. np children that were started with the other answer are restarted.
- **Not built:** images to the server, a token per folder, and retries. np reports an unreachable server as
  `offline`, and a search then answers from words, as np does.

## 3. The search that stopped waiting

### What is known

- Chat searches go to np's second connection, the reader. An embed or a scan on the first connection does not block
  them; the reader exists for exactly that.
- Jott's 60 s deadline starts when the request is written to np, so time spent waiting in Jott's queue does not count.
  The time was spent inside np.
- **One cause is in Jott and certain.** When Jott stops waiting, np keeps working on the abandoned search, and the
  reader answers one request at a time. The model's next search, usually sent right after the error, queues inside np
  behind the abandoned one, and its own 60 s start immediately. One slow search becomes a run of failures.
- **What made the first search slow is not known.** Candidates: the reader's first use loading the embedding model,
  and the reranker model loading on the first reranked search. On a computer without a GPU, either can take tens of
  seconds. The diagnostics drawer records each search with its duration, so the log of the failing session would
  settle it.

### What changes

- **Searches from the chat get a longer deadline (180 s)** and say what they are waiting for. The palette keeps 60 s,
  because a search box should not appear frozen for three minutes.
- **The chat shows a step while a search runs** ("searching “buzzards” … 12 s"), so a slow search reads as slow, not
  hung.
- **A search that timed out is retried once, without reranking.** If that also fails, the model gets np's words and
  the hint "np may still be loading a model. Try again in a moment." The model can then say so instead of guessing.
- **No new search is sent while np is still working on one Jott abandoned.** The pool marks the reader as busy until
  the late answer arrives (np does answer, and the answer is currently dropped). A search sent in the meantime waits
  for it, under its own deadline, rather than queueing behind it unseen. If the late answer never comes, the reader is
  restarted after the longer deadline.
- **The reader warms up when the chat panel opens**: one empty search, so the model load happens while the person is
  typing.

## 4. Local tools for the chat

All of them are read-only and answer from Jott's own state. They never touch the network and never write.

| Tool | Answers | From |
| --- | --- | --- |
| `current_time` | local date, time, weekday, time zone and ISO week | the system clock |
| `index_status` | notes in the folder; how many np has embedded, keyword-indexed, or not reached yet; whether an index or embed run is going and how far it is; whether the embedding model and the reranker are ready | Jott's per-file stamps, the ingest queue, `models.list` |
| `recent_notes` | the notes changed in a period ("since yesterday", "last 7 days"), newest first, with their dates | the folder tree Jott already holds |
| `open_tasks` | the open tasks np stored, with the note and the date each came from, optionally filtered by folder or date | `items.list` (np 0.9) |
| `note_info` | a note's size, last change, word count and headings, without its full text | the file on disk |

- **Why these five**: questions about time ("what did I write last week?") fail without the date. Questions about the
  answer's reliability ("why didn't you find X?") are answered by `index_status`. If it reports 400 notes not yet
  embedded, the model can say so. `recent_notes` and `open_tasks` answer the two most common questions about a notes
  folder without a search. `note_info` lets the model decide whether a note is worth reading in full before it spends
  12,000 characters of its context on it.
- **They are offered like the others**: a tool that cannot work is not offered. `open_tasks` needs an np that knows
  `items.list`.
- Each call is one step line in the panel: "checked the index · 1,204 of 1,310 notes embedded".

## How it is built and checked

One branch per part, in this order, because each stands alone: **3** (search), **4** (tools), **1** (models), then **2**
if it is chosen, after note-processor has the provider.

- Search: core tests with the fake np holding an answer past the deadline, for the retry, the late answer and the
  "busy reader" rule.
- Tools: the chat-loop tests drive each tool through the fake LLM, with a fixed clock for `current_time`.
- Models: core tests that opening a folder or turning reranking on never starts a fetch. Front-end tests for the
  Models section and the first-start card, plus the harness so the section can be seen.
- Each part is checked in the installed build on Windows before it is released, as the scroll fix showed is needed.

## Questions for review

- **A. External embedding model:** open the provider work in note-processor, or leave it for later? Jott's half cannot
  start until np's exists.
- **B. Existing installs** that already said *yes* to embeddings, or already have the reranker: they keep what they
  have, and the first-start card is not shown to them. Agreed?
- **C. The 180 s chat deadline:** acceptable, or would you rather have the chat give up sooner?
- **D. The tool list:** anything to add or drop? Candidates left out on purpose: anything that writes (creating a
  note, ticking a task), and anything that reaches the network (a web search).
