# Chat with your notes — design

**Status:** reviewed. The answers to the review questions are recorded at the end; the sections above already follow them.

## What is asked

1. A chat panel in Jott, talking to an **OpenAI-compatible LLM endpoint** that the person configures (base URL, API
   token, model).
2. The model answers from the notes in the open folder, and it can use **np's search and its reranker** to find them.
3. The reranker as a **tool the model can choose to call**: np's local one, or an **external rerank endpoint**.

## Where it lives, and why

np is the search engine, and its rules exclude both halves of this request. Its reranker reads local weights only,
and its `embeddings.provider = "openai-compatible"` parses but is refused, because np does not reach out over the
network for a model. Jott's own rule is never to edit np. So the chat lives in **Jott**:

- **`jott-core` (Rust) talks to the endpoint.** The webview never holds the token and never makes the request. This
  also avoids CORS, which most self-hosted servers do not configure for a `tauri://` origin.
- **np stays the search engine.** The chat's tools call the same `search` the palette uses, through the same session,
  with the same rerank switch.
- **The token lives in Windows Credential Manager** (the `keyring` crate; the macOS Keychain and the Secret Service on
  Linux come with it). It is never stored in Jott's config file, never in local storage, never in a log line, and
  never in the diagnostics journal. The base URL and the model name are ordinary settings.
- **TLS trusts the operating system's certificate store** (`rustls-platform-verifier`), so an endpoint behind a
  company's TLS-inspecting proxy works where np's downloader did not.

## The window

- **A panel on the right of the note**, opened by **Ctrl+L**, by a chat button in the top bar, or by the palette
  command *Ask your notes*. It can be resized and hidden like the sidebar. With no note open, it can fill the middle.
- **One conversation at a time**, with a *New chat* button. The answer streams in as it is written.
- **Every note the answer used is a link** under the answer (*Used: kestrel, field-log / 2026-11-14*). A click opens
  the note in the editor beside the chat. The model is told to cite paths, and Jott turns every path that exists in
  the folder into a link.
- **What the model did is shown, folded:** *searched "buzzards" · read field-log/2026-11-14*. A person can check what
  it looked at without reading a log.
- **Stop** cancels a running answer. **Esc** in the panel's input box gives the focus back to the note.

## Settings: a new *Chat* section

| Field | Notes |
|---|---|
| Base URL | e.g. `https://llm.example/v1`. Jott appends `/chat/completions` and `/models`. |
| API token | Masked and write-only: the field shows *saved* and offers *Replace* and *Remove*. Stored in Credential Manager. |
| Model | A list filled from `GET /models`, with free text as a fallback for servers that do not list. |
| Test connection | Calls `GET /models` with the token and says what came back: *Connected, 12 models*, *The token was refused (401)*, *No server at this address*. |
| Notes per search | How many hits one search hands the model (default 8). |
| Use the reranker | Follows the search setting unless switched here. |

"Logging in" means saving a token that *Test connection* has accepted. There is no account and no OAuth.

## How the model reaches the notes

### With tool calling (preferred)

Jott offers the model read-only tools through the standard `tools` field of chat completions:

| Tool | Does |
|---|---|
| `search_notes(query, limit?, rerank?)` | np's search in the open folder: hybrid, keyword or semantic as the search settings say. It returns path, title, snippet and score. `rerank` asks np's local reranker to reorder the hits; it is offered only when this np can rerank and the model is on disk. |
| `rerank_notes(query, paths)` | Reorders notes the model has already collected, from any searches or browsing, by how well each answers `query`, using the **external rerank endpoint**. It returns each path with its relevance score, best first. Offered only when an endpoint is configured. |
| `read_note(path)` | The note's text, capped (default 12k characters, with *truncated* said plainly). Only paths inside the open folder; `..`, absolute paths and symlinks that leave the folder are refused. |
| `list_folder(path?)` | Names in a folder, so the model can browse when a search misses. |

The loop runs in `jott-core`. Each turn sends the conversation, runs the tool calls the model asks for, and sends the
results back. It stops at a final answer, at **Stop**, or after a cap of tool rounds (default 6), and the cap says so
in the panel rather than failing silently.

### Without tool calling

Some local models and servers have no `tools`. When the endpoint refuses the field, or the person switches tools off,
Jott **searches first**: it runs `search_notes` with the person's question, puts the top notes' text (within the same
caps) into the prompt, and asks the model to answer from them and cite their paths. Fewer round-trips, less clever,
works everywhere.

### What the model is told

A short system prompt: answer from the notes; say when they do not contain the answer; cite paths; never invent a
path. The folder's name is included. Nothing else about the machine or the person is.

## Privacy, said where it matters

Chatting **sends note text to the endpoint**: whatever the tools return and whatever the person types. The first time
a folder is used with chat, the panel says so in one sentence, naming the endpoint's host, and asks before the first
message leaves. A host on `localhost` or a private address is said to be "on this computer" or "on your network".
The answer is remembered per folder and per endpoint host. Changing the endpoint asks again.

## Reranking as the model's choice

The model decides when ranking is worth a call. A quick lookup can skip it, while a question that gathers notes
from several searches can rank the whole set at the end. There are two ways it can rank.

**np's local reranker, through `search_notes(rerank: true)`.** np reranks only its own search hits, and np cannot
be changed from Jott, so the local model is an option on a search rather than a tool of its own.

**An external endpoint, through `rerank_notes`.** OpenAI has no rerank API. The shape self-hosted servers agree on
is Cohere's, served by vLLM, llama.cpp's server (`--reranking`), Hugging Face TEI, Infinity and LiteLLM:

```
POST {base}/rerank
{ "model": "...", "query": "...", "documents": ["...", "..."], "top_n": 8 }
-> { "results": [ { "index": 3, "relevance_score": 0.91 }, ... ] }
```

Jott reads each path's title and body the way np's `search.rerank_text = "title-body"` does, caps each document
(default 4k characters), sends at most 40 documents per call, and returns the paths best first. Paths outside the
folder are refused, as `read_note` refuses them. When the endpoint fails, the tool answers with the reason and the
paths in the order they came, so the model can carry on without the ranking.

**Settings:** the *Chat* section gets a *Rerank endpoint* group with its own base URL, token (Credential Manager
again), model and *Test connection*. The endpoint is optional: with none set, `rerank_notes` is not offered.

**Out of scope:** the palette keeps np's own reranking. Reranking the palette remotely would mean a network round
trip on every pause in typing, and nobody asked for it.

## How it gets built

1. `jott-core::llm`: endpoint config, a Credential Manager wrapper, `GET /models`, a streaming chat-completions
   client (SSE), and tool-call parsing. Tests run against a local fake server (a tiny HTTP server in the test, no
   Python), covering 401, 404, a stream cut halfway, tools refused, and a tool round cap.
2. `jott-core::chat`: the tool loop, the tools on top of the existing session and vault, the path guard, and
   the caps.
3. IPC: `chat.send` / `chat.stop` / `chat.reset`, and events for streamed text and tool steps.
4. Window: the `ChatPanel.svelte` panel, the Settings section, the consent sentence, Ctrl+L, and the palette command.
5. Release, with a device sheet for Windows: Credential Manager, a corporate proxy, and a self-hosted endpoint
   (LM Studio or llama.cpp for chat, llama.cpp `--reranking` or TEI for reranking).

Step 1 includes the rerank client (`POST /rerank`, the same fake-server tests), and step 2 includes the
`rerank_notes` tool.

## Answers given on review

1. **Chats are not saved** in the first version. A conversation lasts until *New chat* or until Jott closes.
2. **The tools are read-only.** The model cannot create, edit or move notes.
3. **Self-hosted endpoints only for now**: vLLM, llama.cpp's server, LM Studio and Ollama's `/v1`. Hosted services
   (OpenAI, Azure) are not a target. Anything that speaks the same protocol may well work, but it is not tested or
   promised.
4. **The reranker is a tool the model can choose to use**, not a change to the palette. See *Reranking as the
   model's choice*.

## Where the build differs from this design

- **The panel does not fill the middle when no note is open.** It stays a column on the right, which is enough for a
  first version, and the empty pane beside it still shows recent notes.
- **Ctrl+L replaces CodeMirror's own Ctrl+L** (select line) inside the editor. Otherwise one key press would do two
  things.
- **The panel's command is called *Ask your notes***, both in the palette and on the top-bar button.
- **The token can be left empty.** Many self-hosted servers need none, so the token is optional, and Jott sends no
  `Authorization` header without one.
- **The settings file is `chat.json` in Jott's data folder.** It is written beside itself and renamed into place, and
  it is readable by its owner only, like the registry. A file that cannot be read starts from the defaults.
- **A model that refused tools is not offered them again** for the rest of the conversation, or until the settings
  are saved again. Without this it would sit through the same refusal on every question.
- **Notifications move left of the panel** while it is open, so none covers its input.
