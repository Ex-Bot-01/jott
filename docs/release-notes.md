# Jott 0.2.0 — ask your notes

Jott can now answer questions about the notes in the open folder, using a model server you run yourself. The model
searches with Jott's own search, reads the notes it needs, can rank what it found, and says which notes it used. Each
one is a link.

Design: `docs/superpowers/specs/2026-12-02-chat-design.md`, with the answers given on review and, at the end, where
the build differs. Screenshots: `docs/superpowers/specs/2026-12-02-chat/`.

## What you'll see

### The chat

- **Ctrl+L, the speech-bubble button in the top bar, or *Ask your notes* in the palette** opens a panel to the right
  of the note. Drag its edge to resize it. Jott remembers whether it was open and how wide.
- **Type a question and press Enter.** Shift+Enter adds a line. The answer appears as it is written.
- **What the model did is folded above the answer**, for example *2 steps · read field-log/2026-11-14.md*. Click to see
  every search and every note it read.
- **Notes the answer cites become links**, in the text and in the *Used:* line under it. A click opens the note.
  A path the model made up stays plain text, so it cannot look like something you could open.
- **Stop** ends an answer that is still being written. **New chat** (the + in the panel) starts over. Conversations
  are not saved: closing Jott or opening another folder starts a new one.
- **Escape in the chat's input** gives the keyboard back to the note. It no longer closes the note.

### Before any note text leaves

The first time you ask in a folder, the panel names every server that would receive note text and where it is: *on
this computer*, *on your network* or *on the internet*. It then asks whether to allow it for this folder. *Not now*
puts your question back in the box, and nothing is sent. The answer is remembered per folder and per server.
Changing the server asks again.

### Settings → Chat

- **Server address**, for example `http://localhost:1234/v1` for LM Studio, `http://localhost:11434/v1` for Ollama, or
  your vLLM or llama.cpp server.
- **API token**, which is optional. It is kept in Windows Credential Manager, never in a file, and the settings only
  say whether one is saved. You can *Remove* it, or type a new one to replace it.
- **Model**: *Test connection* lists the server's models.
- **Let the model search and read the notes itself.** This needs a model with tool calling. When a model cannot call
  tools, Jott says so, searches for your question itself, and hands the model the best notes instead.
- **Notes per search** (8 unless you change it).
- **External ranking model (optional)**: a server with a `/rerank` endpoint, such as llama.cpp with `--reranking`,
  Text Embeddings Inference or vLLM. When it is set, the model can use it to order the notes it found. With np's own
  ranking model on disk, the model can also ask a search to be reranked.

### What the model can and cannot do

It can search the folder, read a note, list a folder, and rank notes. It cannot create, change, move or delete
anything. Only notes inside the open folder can be read.

## Changed

- **Ctrl+L in the editor** opens the chat instead of selecting the line.

## Not yet tried on Windows

Everything above was built and checked against a fake server, in the automated tests and in the browser harness.
Nothing has talked to a real model server from the Windows app yet. `docs/testing-on-windows.md` §2b-zn is the sheet
for that check.
