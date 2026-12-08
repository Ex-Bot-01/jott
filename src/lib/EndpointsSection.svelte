<script lang="ts">
  // Settings → Endpoints: every model server Jott talks to, in one place — the chat model, the embedding server and
  // the ranking server — with one token for all of them or one each. Tokens are write-only here: core puts them in the
  // credential store and the window is only told whether one is saved. One Save applies everything, including whether
  // note-processor takes its vectors from the embedding server, so a server that is set up is also a server in use.

  import { onMount } from 'svelte'
  import * as ipc from './ipc'
  import type { ChatFailure, ChatStatus, EmbedServerSettings, EmbedServerView, IpcError, Place, TokensStatus } from './ipc'
  import { placeWords } from './chat'
  import { reembedWarning, serverStateLine } from './embedServer'

  let {
    folderName = null,
    onchanged = () => {},
  }: {
    /** The open folder's name; the embedding server is switched on and allowed per folder. */
    folderName?: string | null
    /** Something was saved that the window shows elsewhere (the model dot, the consent card). */
    onchanged?: () => void
  } = $props()

  type Slot = 'chat' | 'rerank' | 'embed'
  interface Form {
    chatBase: string
    chatModel: string
    rerankBase: string
    rerankModel: string
    embedBase: string
    embedModel: string
    embedDim: number | null
    prefixDoc: string
    prefixQuery: string
    useEmbed: boolean
  }

  let chat = $state<ChatStatus | null>(null)
  let server = $state<EmbedServerView | null>(null)
  let tokens = $state<TokensStatus>({ shared: false, sharedSaved: false, secretError: null })
  let form = $state<Form>(blank())
  let shared = $state(false)
  let drafts = $state<Record<Slot | 'shared', string>>({ shared: '', chat: '', rerank: '', embed: '' })
  let models = $state<string[]>([])
  let tested = $state<Record<Slot, { ok: boolean; text: string } | null>>({ chat: null, rerank: null, embed: null })
  let testing = $state<Slot | null>(null)
  let busy = $state(false)
  let saved = $state<string | null>(null)
  let failure = $state<string | null>(null)
  /** The server was switched on and this folder has not been allowed to send it note text yet. */
  let askAllow = $state(false)

  function blank(): Form {
    return { chatBase: '', chatModel: '', rerankBase: '', rerankModel: '', embedBase: '', embedModel: '', embedDim: null, prefixDoc: '', prefixQuery: '', useEmbed: false }
  }

  function formOf(c: ChatStatus, s: EmbedServerView): Form {
    return {
      chatBase: c.settings.baseUrl,
      chatModel: c.settings.model,
      rerankBase: c.settings.rerankBaseUrl,
      rerankModel: c.settings.rerankModel,
      embedBase: s.settings.baseUrl,
      embedModel: s.settings.model,
      embedDim: s.settings.dim,
      prefixDoc: s.settings.prefixDoc,
      prefixQuery: s.settings.prefixQuery,
      // A server that was never set up starts ticked: whoever fills it in means to use it.
      useEmbed: s.inUse || !s.ready,
    }
  }

  function take(c: ChatStatus, s: EmbedServerView, t: TokensStatus) {
    chat = c
    server = s
    tokens = t
    form = formOf(c, s)
    shared = t.shared
  }

  function words(e: unknown): string {
    return (e as ChatFailure | IpcError)?.message ?? String(e)
  }

  async function readTokens(): Promise<TokensStatus> {
    try {
      return await ipc.tokensStatus()
    } catch {
      return { shared: false, sharedSaved: false, secretError: null }
    }
  }

  onMount(async () => {
    try {
      const [c, s, t] = await Promise.all([ipc.chatStatus(), ipc.embedServerStatus(), readTokens()])
      take(c, s, t)
    } catch (e) {
      failure = words(e)
    }
  })

  const width = $derived(form.embedDim === null || Number.isNaN(Number(form.embedDim)) || String(form.embedDim) === '' ? null : Number(form.embedDim))
  const embedSettings = $derived<EmbedServerSettings>({
    baseUrl: form.embedBase,
    model: form.embedModel,
    dim: width,
    prefixDoc: form.prefixDoc,
    prefixQuery: form.prefixQuery,
  })
  const dirty = $derived(
    chat !== null &&
      server !== null &&
      (JSON.stringify({ ...form, embedDim: width }) !== JSON.stringify(formOf(chat, server)) ||
        shared !== tokens.shared ||
        Object.values(drafts).some((d) => d.trim() !== '')),
  )
  const warning = $derived(server ? reembedWarning(server.settings, embedSettings, server.inUse) : null)

  function tokenFor(slot: Slot): string | null {
    const typed = shared ? drafts.shared : drafts[slot]
    return typed.trim() || null
  }

  function savedFor(slot: Slot): boolean {
    if (slot === 'embed') return server?.tokenSaved ?? false
    return slot === 'chat' ? (chat?.chatTokenSaved ?? false) : (chat?.rerankTokenSaved ?? false)
  }

  function where(host: string | null | undefined, place: Place | null | undefined): string | null {
    return host && place ? `${host} is ${placeWords(place)}.` : null
  }

  async function test(slot: Slot) {
    testing = slot
    tested[slot] = null
    try {
      if (slot === 'embed') {
        const answered = await ipc.embedServerTest(form.embedBase, form.embedModel, tokenFor('embed'))
        const differs = width !== null && width !== answered
        tested.embed = {
          ok: true,
          text: differs ? `Connected · its vectors are ${answered} wide, not ${width}. The width was changed to match.` : `Connected · its vectors are ${answered} wide.`,
        }
        form.embedDim = answered
      } else if (slot === 'chat') {
        const list = await ipc.chatTest('chat', form.chatBase, form.chatModel, tokenFor('chat'))
        models = list
        const has = form.chatModel && list.includes(form.chatModel)
        tested.chat = {
          ok: true,
          text:
            list.length === 0
              ? 'Connected. The server lists no models, so type the model name.'
              : `Connected · ${list.length} ${list.length === 1 ? 'model' : 'models'}${form.chatModel && !has ? ` · ${form.chatModel} is not among them` : ''}`,
        }
        if (!form.chatModel && list.length === 1) form.chatModel = list[0]
      } else {
        await ipc.chatTest('rerank', form.rerankBase, form.rerankModel, tokenFor('rerank'))
        tested.rerank = { ok: true, text: 'Connected · the ranking model answered.' }
      }
    } catch (e) {
      tested[slot] = { ok: false, text: words(e) }
    } finally {
      testing = null
    }
  }

  async function save() {
    if (!chat || !server) return
    failure = null
    saved = null
    askAllow = false
    busy = true
    try {
      let t = tokens
      if (shared !== t.shared) t = await ipc.tokensSetShared(shared)
      if (shared && drafts.shared.trim()) t = await ipc.tokensSetSharedToken(drafts.shared)
      await ipc.chatSaveSettings({
        ...chat.settings,
        baseUrl: form.chatBase,
        model: form.chatModel,
        rerankBaseUrl: form.rerankBase,
        rerankModel: form.rerankModel,
      })
      if (!shared) {
        if (drafts.chat.trim()) await ipc.chatSetToken('chat', drafts.chat)
        if (drafts.rerank.trim()) await ipc.chatSetToken('rerank', drafts.rerank)
      }
      let s = server
      if (JSON.stringify(embedSettings) !== JSON.stringify(s.settings)) s = await ipc.embedServerSave(embedSettings)
      if (!shared && drafts.embed.trim()) s = await ipc.embedServerSetToken(drafts.embed)
      // Saving is using: the setting that used to need a second button nobody found.
      if (folderName !== null && s.npSupports) {
        if (form.useEmbed && s.ready && !s.inUse) s = await ipc.embedServerUse(true)
        else if (!form.useEmbed && s.inUse) s = await ipc.embedServerUse(false)
      }
      drafts = { shared: '', chat: '', rerank: '', embed: '' }
      const [c, fresh] = await Promise.all([ipc.chatStatus(), ipc.embedServerStatus()])
      take(c, fresh, t)
      askAllow = fresh.inUse && !fresh.allowedHere && folderName !== null && fresh.host !== null
      saved = 'Saved.'
      onchanged()
    } catch (e) {
      failure = words(e)
    } finally {
      busy = false
    }
  }

  async function allowHere() {
    failure = null
    try {
      server = await ipc.embedServerAllow()
      askAllow = false
      onchanged()
    } catch (e) {
      failure = words(e)
    }
  }

  async function removeToken(slot: Slot | 'shared') {
    failure = null
    try {
      if (slot === 'shared') tokens = await ipc.tokensSetSharedToken(null)
      else if (slot === 'embed') server = await ipc.embedServerSetToken(null)
      else chat = await ipc.chatSetToken(slot, null)
    } catch (e) {
      failure = words(e)
    }
  }
</script>

{#snippet token(slot: Slot, testid: string)}
  {#if !shared}
    <div class="field">
      <span>API token</span>
      <!-- Only while the mode on screen is the saved one: until a switch away from one shared token is saved, every
           endpoint still reads the shared token, and Remove here would remove that. -->
      {#if shared === tokens.shared && savedFor(slot) && !drafts[slot]}
        <div class="saved-token">
          <span data-testid="{testid}-saved">A token is saved.</span>
          <button type="button" class="flat" data-testid="{testid}-remove" onclick={() => removeToken(slot)}>Remove</button>
        </div>
      {/if}
      <input
        type="password"
        data-testid={testid}
        autocomplete="off"
        placeholder={shared === tokens.shared && savedFor(slot) ? 'Type a new token to replace it' : 'Leave empty if the server needs none'}
        bind:value={drafts[slot]}
      />
    </div>
  {/if}
{/snippet}

<fieldset class="endpoints" data-testid="settings-endpoints">
  <legend>Endpoints</legend>
  <p class="hint">
    The model servers Jott talks to. Each speaks the OpenAI API — LM Studio, llama.cpp, Ollama, vLLM, Text Embeddings
    Inference or a company gateway. Addresses usually end in <code>/v1</code>.
  </p>

  {#if chat === null || server === null}
    <p class="hint">{failure ? `The endpoint settings could not be read: ${failure}` : 'Reading…'}</p>
  {:else}
    <div class="tokens" role="radiogroup" aria-label="API tokens">
      <span class="label">API tokens</span>
      <label class="choice">
        <input type="radio" name="token-mode" data-testid="token-mode-shared" checked={shared} onchange={() => (shared = true)} />
        <span>One token for all endpoints</span>
      </label>
      <label class="choice">
        <input type="radio" name="token-mode" data-testid="token-mode-each" checked={!shared} onchange={() => (shared = false)} />
        <span>A separate token for each endpoint</span>
      </label>
      {#if shared}
        <div class="field shared">
          {#if tokens.sharedSaved && !drafts.shared}
            <div class="saved-token">
              <span data-testid="shared-token-saved">A token is saved and used for every endpoint.</span>
              <button type="button" class="flat" data-testid="shared-token-remove" onclick={() => removeToken('shared')}>Remove</button>
            </div>
          {/if}
          <input
            type="password"
            data-testid="shared-token"
            autocomplete="off"
            placeholder={tokens.sharedSaved ? 'Type a new token to replace it' : 'The token every endpoint uses'}
            bind:value={drafts.shared}
          />
        </div>
      {/if}
    </div>

    <section class="endpoint" data-testid="endpoint-chat">
      <header>
        <b>Chat model</b>
        <span class="role">Answers in the chat and converts notes to OKF.</span>
      </header>
      <div class="grid">
        <label class="field">
          <span>Address</span>
          <input type="url" data-testid="chat-base-url" placeholder="http://localhost:1234/v1" bind:value={form.chatBase} spellcheck="false" />
        </label>
        <label class="field">
          <span>Model</span>
          <input data-testid="chat-model" list="endpoint-chat-models" placeholder="the model's id" bind:value={form.chatModel} spellcheck="false" />
          <datalist id="endpoint-chat-models">
            {#each models as m (m)}<option value={m}></option>{/each}
          </datalist>
        </label>
      </div>
      {@render token('chat', 'chat-token')}
      <div class="actions">
        <button type="button" data-testid="chat-test" disabled={!form.chatBase.trim() || testing !== null} onclick={() => test('chat')}>
          {testing === 'chat' ? 'Testing…' : 'Test connection'}
        </button>
        {#if tested.chat}<span class="result" class:bad={!tested.chat.ok} data-testid="chat-test-result">{tested.chat.text}</span>{/if}
        {#if where(chat.host, chat.place)}<span class="result">{where(chat.host, chat.place)}</span>{/if}
      </div>
    </section>

    <section class="endpoint" data-testid="model-server">
      <header>
        <b>Embeddings</b>
        <span class="role">Lets search find notes by meaning. Optional — the model on this computer is the other way.</span>
      </header>
      <div class="grid">
        <label class="field">
          <span>Address</span>
          <span class="with-button">
            <input type="url" data-testid="server-base-url" placeholder="http://localhost:8080/v1" bind:value={form.embedBase} spellcheck="false" />
            {#if form.chatBase.trim() && form.embedBase !== form.chatBase}
              <button type="button" class="flat small" data-testid="server-same-as-chat" onclick={() => (form.embedBase = form.chatBase)}>Same as chat</button>
            {/if}
          </span>
        </label>
        <label class="field">
          <span>Model</span>
          <input data-testid="server-model" placeholder="e.g. qwen3-embedding-0.6b" bind:value={form.embedModel} spellcheck="false" />
        </label>
        <label class="field narrow">
          <span>Width</span>
          <input type="number" min="1" max="65535" data-testid="server-dim" bind:value={form.embedDim} />
        </label>
      </div>
      {@render token('embed', 'server-token')}
      <details class="more">
        <summary>Prefixes</summary>
        <p class="hint">Some models want a fixed text before each note or question, such as <code>query: </code>. Leave empty if yours does not.</p>
        <div class="grid">
          <label class="field">
            <span>Before each note</span>
            <input data-testid="server-prefix-doc" bind:value={form.prefixDoc} spellcheck="false" />
          </label>
          <label class="field">
            <span>Before each question</span>
            <input data-testid="server-prefix-query" bind:value={form.prefixQuery} spellcheck="false" />
          </label>
        </div>
      </details>
      <div class="actions">
        <button type="button" data-testid="server-test" disabled={!form.embedBase.trim() || !form.embedModel.trim() || testing !== null} onclick={() => test('embed')}>
          {testing === 'embed' ? 'Testing…' : 'Test and fill in the width'}
        </button>
        {#if tested.embed}<span class="result" class:bad={!tested.embed.ok} data-testid="server-test-result">{tested.embed.text}</span>{/if}
      </div>
      <p class="hint">The test sends the word “test”, never a note.</p>
      <label class="check">
        <input type="checkbox" data-testid="server-use" bind:checked={form.useEmbed} disabled={folderName === null || !server.npSupports} />
        <span>
          Use this server to embed notes instead of the model on this computer
          {#if folderName === null}<em>(open a folder first)</em>{:else if !server.npSupports}<em>(needs note-processor 0.10.0 or newer)</em>{/if}
        </span>
      </label>
      <p class="state" data-testid="server-state">{serverStateLine(server)}</p>
      {#if where(server.host, server.place)}<p class="hint">{where(server.host, server.place)}</p>{/if}
      {#if warning && dirty}<p class="warn" data-testid="server-reembed">{warning}</p>{/if}
      {#if askAllow && folderName && server.host && server.place}
        <div class="allow card" data-testid="server-allow-card">
          <p>
            Embedding sends the text of notes from {folderName} to {server.host} ({placeWords(server.place)}), which computes
            their vectors. Allow it for this folder?
          </p>
          <div class="actions">
            <button type="button" class="primary" data-testid="server-allow" onclick={allowHere}>Allow for {folderName}</button>
            <button type="button" data-testid="server-allow-later" onclick={() => (askAllow = false)}>Not now</button>
          </div>
        </div>
      {/if}
    </section>

    <section class="endpoint" data-testid="endpoint-rerank">
      <header>
        <b>Reranking</b>
        <span class="role">Optional. A <code>/rerank</code> endpoint the chat model can use to order the notes it found.</span>
      </header>
      <div class="grid">
        <label class="field">
          <span>Address</span>
          <span class="with-button">
            <input type="url" data-testid="rerank-base-url" placeholder="http://localhost:8080/v1" bind:value={form.rerankBase} spellcheck="false" />
            {#if form.chatBase.trim() && form.rerankBase !== form.chatBase}
              <button type="button" class="flat small" data-testid="rerank-same-as-chat" onclick={() => (form.rerankBase = form.chatBase)}>Same as chat</button>
            {/if}
          </span>
        </label>
        <label class="field">
          <span>Model</span>
          <input data-testid="rerank-model" placeholder="e.g. bge-reranker-v2-m3" bind:value={form.rerankModel} spellcheck="false" />
        </label>
      </div>
      {@render token('rerank', 'rerank-token')}
      <div class="actions">
        <button type="button" data-testid="rerank-test" disabled={!form.rerankBase.trim() || testing !== null} onclick={() => test('rerank')}>
          {testing === 'rerank' ? 'Testing…' : 'Test connection'}
        </button>
        {#if tested.rerank}<span class="result" class:bad={!tested.rerank.ok}>{tested.rerank.text}</span>{/if}
      </div>
    </section>

    <div class="actions save">
      <button type="button" class="primary" data-testid="endpoints-save" disabled={!dirty || busy} onclick={save}>{busy ? 'Saving…' : 'Save'}</button>
      {#if saved && !dirty}<span class="result" data-testid="endpoints-saved">{saved}</span>{/if}
      {#if failure}<span class="result bad" data-testid="endpoints-error">{failure}</span>{/if}
    </div>
    {#each [chat.secretError, server.secretError, tokens.secretError].filter(Boolean) as error, i (i)}
      <p class="result bad">The credential store could not be read: {error}</p>
    {/each}
  {/if}
  <p class="hint">Tokens are kept in Windows Credential Manager, never in a file.</p>
</fieldset>

<style>
  .hint {
    margin: 0 0 10px;
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.5;
  }
  .tokens {
    display: grid;
    gap: 4px;
    margin: 4px 0 14px;
  }
  .label {
    font-size: 12.5px;
    color: var(--muted);
  }
  .choice,
  .check {
    display: flex;
    gap: 8px;
    align-items: baseline;
  }
  .check {
    margin: 6px 0 4px;
  }
  .check em {
    color: var(--muted);
    font-style: normal;
    font-size: 12.5px;
  }
  .shared {
    margin: 6px 0 0 22px;
    max-width: 30rem;
  }
  .endpoint {
    margin: 0 0 14px;
    padding: 12px 14px;
    border: 1px solid var(--line);
    border-radius: 10px;
  }
  .endpoint header {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 10px;
    margin-bottom: 10px;
  }
  .role {
    color: var(--muted);
    font-size: 12.5px;
  }
  .grid {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    gap: 0 12px;
  }
  .grid .narrow {
    grid-column: 1;
  }
  .field {
    display: grid;
    gap: 4px;
    margin-bottom: 10px;
    min-width: 0;
  }
  .field > span:first-child {
    font-size: 12.5px;
    color: var(--muted);
  }
  .field.narrow input {
    width: 8rem;
  }
  .with-button {
    display: flex;
    gap: 6px;
    min-width: 0;
  }
  .with-button input {
    flex: 1;
    min-width: 0;
  }
  .small {
    flex: none;
    font-size: 12px;
    padding: 2px 8px;
  }
  input[type='url'],
  input[type='password'],
  input:not([type]),
  input[type='number'] {
    padding: 6px 8px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    min-width: 0;
  }
  .saved-token {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
  }
  .saved-token button {
    padding: 2px 6px;
    border: 0;
    background: none;
    color: var(--accent);
  }
  .more {
    margin: 0 0 8px;
  }
  .more summary {
    cursor: pointer;
    margin-bottom: 6px;
    font-size: 12.5px;
  }
  .actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin: 2px 0 6px;
  }
  .actions.save {
    margin-top: 4px;
  }
  .state {
    margin: 2px 0 4px;
    font-size: 12.5px;
  }
  .allow {
    margin-top: 8px;
    padding: 10px 12px;
  }
  .allow p {
    margin: 0 0 6px;
    line-height: 1.5;
  }
  .result {
    font-size: 12.5px;
    color: var(--muted);
  }
  .result.bad,
  .warn {
    color: #b0552b;
    font-size: 12.5px;
  }
  @media (max-width: 720px) {
    .grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  @media (prefers-color-scheme: dark) {
    .result.bad,
    .warn {
      color: #e08a5c;
    }
  }
</style>
