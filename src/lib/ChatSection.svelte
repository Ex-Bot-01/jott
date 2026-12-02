<script lang="ts">
  // Settings → Chat: where the model server is, its token, which model answers, and an optional ranking server.
  // Tokens are write-only here: the field takes a new one and core puts it in the credential store; the window is only
  // ever told whether one is saved.

  import { onMount } from 'svelte'
  import * as ipc from './ipc'
  import type { ChatFailure, ChatSettings, ChatStatus, TokenSlot } from './ipc'

  let status = $state<ChatStatus | null>(null)
  let form = $state<ChatSettings>({ baseUrl: '', model: '', useTools: true, notesPerSearch: 8, rerankBaseUrl: '', rerankModel: '' })
  let tokens = $state<Record<TokenSlot, string>>({ chat: '', rerank: '' })
  let models = $state<string[]>([])
  let tested = $state<Record<TokenSlot, { ok: boolean; text: string } | null>>({ chat: null, rerank: null })
  let testing = $state<TokenSlot | null>(null)
  let saved = $state<string | null>(null)
  let failure = $state<string | null>(null)

  function take(next: ChatStatus) {
    status = next
    form = { ...next.settings }
  }

  onMount(async () => {
    try {
      take(await ipc.chatStatus())
    } catch (e) {
      failure = (e as ChatFailure)?.message ?? String(e)
    }
  })

  const dirty = $derived(
    status !== null &&
      (JSON.stringify(form) !== JSON.stringify(status.settings) || tokens.chat.trim() !== '' || tokens.rerank.trim() !== ''),
  )

  async function save() {
    failure = null
    saved = null
    try {
      let next = await ipc.chatSaveSettings({ ...form, notesPerSearch: Number(form.notesPerSearch) || 8 })
      for (const slot of ['chat', 'rerank'] as const) {
        if (tokens[slot].trim()) next = await ipc.chatSetToken(slot, tokens[slot])
      }
      tokens = { chat: '', rerank: '' }
      take(next)
      saved = 'Saved.'
    } catch (e) {
      failure = (e as ChatFailure)?.message ?? String(e)
    }
  }

  async function removeToken(slot: TokenSlot) {
    failure = null
    try {
      take(await ipc.chatSetToken(slot, null))
    } catch (e) {
      failure = (e as ChatFailure)?.message ?? String(e)
    }
  }

  async function test(slot: TokenSlot) {
    testing = slot
    tested[slot] = null
    const base = slot === 'chat' ? form.baseUrl : form.rerankBaseUrl
    const model = slot === 'chat' ? form.model : form.rerankModel
    try {
      const list = await ipc.chatTest(slot, base, model, tokens[slot].trim() || null)
      if (slot === 'chat') {
        models = list
        const has = form.model && list.includes(form.model)
        tested.chat = {
          ok: true,
          text:
            list.length === 0
              ? 'Connected. The server lists no models, so type the model name.'
              : `Connected · ${list.length} ${list.length === 1 ? 'model' : 'models'}${form.model && !has ? ` · ${form.model} is not among them` : ''}`,
        }
        if (!form.model && list.length === 1) form.model = list[0]
      } else {
        tested.rerank = { ok: true, text: 'Connected · the ranking model answered.' }
      }
    } catch (e) {
      tested[slot] = { ok: false, text: (e as ChatFailure)?.message ?? String(e) }
    } finally {
      testing = null
    }
  }
</script>

<fieldset class="chat-settings" data-testid="settings-chat">
  <legend>Chat</legend>
  <p class="hint">
    A model server you run, such as LM Studio, llama.cpp, Ollama or vLLM, that speaks the OpenAI chat API. The address usually ends in
    <code>/v1</code>.
  </p>

  {#if status === null}
    <p class="hint">{failure ? `The chat settings could not be read: ${failure}` : 'Reading…'}</p>
  {:else}
  <!-- Drawn only once the saved settings are here: a field typed into earlier would be overwritten when they arrive. -->
  <label class="field">
    <span>Server address</span>
    <input type="url" data-testid="chat-base-url" placeholder="http://localhost:1234/v1" bind:value={form.baseUrl} spellcheck="false" />
  </label>

  <div class="field">
    <span>API token</span>
    {#if status?.chatTokenSaved && !tokens.chat}
      <div class="saved-token">
        <span data-testid="chat-token-saved">A token is saved.</span>
        <button type="button" class="flat" data-testid="chat-token-remove" onclick={() => removeToken('chat')}>Remove</button>
      </div>
    {/if}
    <input
      type="password"
      data-testid="chat-token"
      autocomplete="off"
      placeholder={status?.chatTokenSaved ? 'Type a new token to replace it' : 'Leave empty if the server needs none'}
      bind:value={tokens.chat}
    />
  </div>

  <label class="field">
    <span>Model</span>
    <input data-testid="chat-model" list="chat-models" placeholder="the model's id" bind:value={form.model} spellcheck="false" />
    <datalist id="chat-models">
      {#each models as m (m)}<option value={m}></option>{/each}
    </datalist>
  </label>

  <div class="actions">
    <button type="button" data-testid="chat-test" disabled={!form.baseUrl.trim() || testing !== null} onclick={() => test('chat')}>
      {testing === 'chat' ? 'Testing…' : 'Test connection'}
    </button>
    {#if tested.chat}<span class="result" class:bad={!tested.chat.ok} data-testid="chat-test-result">{tested.chat.text}</span>{/if}
  </div>

  <label class="check">
    <input type="checkbox" data-testid="chat-use-tools" bind:checked={form.useTools} />
    <span>Let the model search and read the notes itself (needs a model with tool calling)</span>
  </label>
  <label class="field narrow">
    <span>Notes per search</span>
    <input type="number" min="1" max="20" data-testid="chat-notes-per-search" bind:value={form.notesPerSearch} />
  </label>

  <details class="rerank" open={!!form.rerankBaseUrl}>
    <summary>External ranking model (optional)</summary>
    <p class="hint">
      A server with a <code>/rerank</code> endpoint, such as llama.cpp with <code>--reranking</code>, Text Embeddings Inference or vLLM. The model may use
      it to order the notes it found.
    </p>
    <label class="field">
      <span>Server address</span>
      <input type="url" data-testid="rerank-base-url" placeholder="http://localhost:8080/v1" bind:value={form.rerankBaseUrl} spellcheck="false" />
    </label>
    <div class="field">
      <span>API token</span>
      {#if status?.rerankTokenSaved && !tokens.rerank}
        <div class="saved-token">
          <span>A token is saved.</span>
          <button type="button" class="flat" onclick={() => removeToken('rerank')}>Remove</button>
        </div>
      {/if}
      <input type="password" data-testid="rerank-token" autocomplete="off" placeholder="Leave empty if the server needs none" bind:value={tokens.rerank} />
    </div>
    <label class="field">
      <span>Model</span>
      <input data-testid="rerank-model" placeholder="e.g. bge-reranker-v2-m3" bind:value={form.rerankModel} spellcheck="false" />
    </label>
    <div class="actions">
      <button type="button" data-testid="rerank-test" disabled={!form.rerankBaseUrl.trim() || testing !== null} onclick={() => test('rerank')}>
        {testing === 'rerank' ? 'Testing…' : 'Test connection'}
      </button>
      {#if tested.rerank}<span class="result" class:bad={!tested.rerank.ok}>{tested.rerank.text}</span>{/if}
    </div>
  </details>

  <div class="actions save">
    <button type="button" class="primary" data-testid="chat-save" disabled={!dirty} onclick={save}>Save</button>
    {#if saved && !dirty}<span class="result" data-testid="chat-saved">{saved}</span>{/if}
    {#if failure}<span class="result bad" data-testid="chat-settings-error">{failure}</span>{/if}
  </div>
  {#if status?.secretError}<p class="result bad">The credential store could not be read: {status.secretError}</p>{/if}
  {/if}
  <p class="hint">Tokens are kept in Windows Credential Manager, not in a file. Chats are not saved.</p>
</fieldset>

<style>
  .hint {
    margin: 0 0 10px;
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.5;
  }
  .field {
    display: grid;
    gap: 4px;
    margin-bottom: 10px;
  }
  .field > span {
    font-size: 12.5px;
    color: var(--muted);
  }
  .field.narrow input {
    width: 6rem;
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
  .actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
    margin-bottom: 12px;
  }
  .result {
    font-size: 12.5px;
    color: var(--muted);
  }
  .result.bad {
    color: #b0552b;
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin-bottom: 10px;
  }
  .rerank {
    margin: 4px 0 14px;
  }
  .rerank summary {
    cursor: pointer;
    margin-bottom: 8px;
  }
  @media (prefers-color-scheme: dark) {
    .result.bad {
      color: #e08a5c;
    }
  }
</style>
