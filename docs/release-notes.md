# Jott 0.3.0 — models when you ask for them

Nothing downloads behind your back any more. The embedding model and the ranking model arrive when you press their
button in Settings → Models. The embedding model can also come from a server you run. The chat got better at slow
searches and has a few new tools. Jott now ships with note-processor 0.10.0.

Design: `docs/superpowers/specs/2026-12-04-models-and-chat-tools-design.md`, including the decisions made on review.

## What you'll see

### Settings → Models

- **One row per model**: the embedding model (highly recommended: search finds notes by meaning, not only by their
  words) and the ranking model (optional: it puts the best matches first). Each row shows its size and its state:
  *not downloaded*, *downloading* with a progress bar, *ready*, or *failed* with note-processor's own words.
- **Download** is the only way a model arrives. **Cancel** stops a download, and the next try starts cleanly.
- **Download the ranking model with your browser instead** moved here from the search panel, for networks where
  note-processor cannot fetch the file itself.
- **A first-start card** says once that the embedding model is highly recommended and the ranking model optional, and
  offers *Open Settings → Models* or *Not now*. It is not shown to anyone whose embeddings are already on.

### An embedding server instead of the local model

- **Settings → Models → Use an embedding server instead**: the server's address, the model name, the width of its
  vectors and, under *Prefixes*, optional text to put before each note or question. Any server that speaks the OpenAI
  embeddings API works, such as llama.cpp, Ollama, vLLM or Text Embeddings Inference.
- **Test and fill in the width** sends the word “test” (never a note) and fills in the width from the answer.
- **The API token** is kept in Windows Credential Manager (`embed-endpoint` under Jott), never in a file.
- **Use this server** points note-processor at it. **Stop using it** goes back to the model on this computer when it
  is downloaded, and turns embeddings off otherwise. Changing the model, the width or a prefix makes note-processor
  embed every note again; the row says so before you save.
- **Each folder is asked first.** Before any note from a folder goes to the server, a card names the server and says
  whether it is on this computer, on your network or on the internet. Until you allow it, that folder's notes are not
  sent anywhere and its searches match words only. The answer is remembered per folder and per server.

### The chat

- **A slow search no longer turns into a run of timeouts.** The chat waits up to three minutes for a search, shows
  which tool is running with a clock beside it, and asks a reranked search again without the ranking model when it
  runs out of time. Opening the panel lets note-processor load its models while you type.
- **New tools for the model**, all read-only and none reaching the network: the date and time where you are, how far
  note-processor has got with the folder (and whether embeddings come from a server), which notes changed recently,
  which tasks are still open, and a note's size, last change and headings without reading it all.

## Changed

- **Opening a folder or switching reranking on no longer downloads the ranking model.** Without the model, results keep
  their order, and Settings → Reranking says to download it in Models.
- **The embedding consent card is gone.** Its *Allow* used to let note-processor download the model during the next
  save. Downloads now start only from Settings → Models, and Jott keeps note-processor's `models.auto_fetch` off.
- **Long notes scroll in the installed app.** They only scrolled in development builds before.
- **note-processor 0.10.0** is inside the installer. An older note-processor still works for everything except the
  embedding server.

## Not yet tried on Windows

Everything above was built and checked in the automated tests, against a stand-in for note-processor and fake servers.
The models panel, the downloads and the embedding server have not been tried in the installed Windows app, and nothing
has talked to a real embedding server yet. `docs/testing-on-windows.md` §2b-zo is the sheet for that check.