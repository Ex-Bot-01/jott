<script lang="ts">
  // Settings → Models' third row: take vectors from an embedding server instead of the model on this computer. The
  // address, model, width and prefixes are saved by core in Jott's data folder; the token goes to the credential store
  // and is write-only here. Core decides which folders may use the server; this row only shows and asks.

  import { onMount } from 'svelte'
  import * as ipc from './ipc'
  import type { ChatFailure, EmbedServerSettings, EmbedServerView, IpcError } from './ipc'
  import { reembedWarning, serverStateLine } from './embedServer'
  import { placeWords } from './chat'

  let view = $state<EmbedServerView | null>(null)
  let form = $state<EmbedServerSettings>({ baseUrl: '', model: '', dim: null, prefixDoc: '', prefixQuery: '' })
  let token = $state('')
  let tested = $state<{ ok: boolean; text: string } | null>(null)
  let testing = $state(false)
  let busy = $state(false)
  let failure = $state<string | null>(null)

  function take(next: EmbedServerView) {
    view = next
    form = { ...next.settings }
  }

  function words(e: unknown): string {
    return (e as ChatFailure | IpcError)?.message ?? String(e)
  }

  onMount(async () => {
    try {
      take(await ipc.embedServerStatus())
    } catch (e) {
      failure = words(e)
    }
  })

  const width = $derived(form.dim === null || Number.isNaN(Number(form.dim)) ? null : Number(form.dim))
  const dirty = $derived(
    view !== null && (JSON.stringify({ ...form, dim: width }) !== JSON.stringify(view.settings) || token.trim() !== ''),
  )
  const warning = $derived(view ? reembedWarning(view.settings, { ...form, dim: width }, view.inUse) : null)

  async function save() {
    failure = null
    busy = true
    try {
      let next = await ipc.embedServerSave({ ...form, dim: width })
      if (token.trim()) next = await ipc.embedServerSetToken(token)
      token = ''
      take(next)
    } catch (e) {
      failure = words(e)
    } finally {
      busy = false
    }
  }

  async function removeToken() {
    failure = null
    try {
      take(await ipc.embedServerSetToken(null))
    } catch (e) {
      failure = words(e)
    }
  }

  async function test() {
    testing = true
    tested = null
    try {
      const answered = await ipc.embedServerTest(form.baseUrl, form.model, token.trim() || null)
      const differs = width !== null && width !== answered
      tested = {
        ok: true,
        text: differs
          ? `Connected · its vectors are ${answered} wide, not ${width}. The width was changed to match.`
          : `Connected · its vectors are ${answered} wide.`,
      }
      form.dim = answered
    } catch (e) {
      tested = { ok: false, text: words(e) }
    } finally {
      testing = false
    }
  }

  async function use(on: boolean) {
    failure = null
    busy = true
    try {
      take(await ipc.embedServerUse(on))
    } catch (e) {
      failure = words(e)
    } finally {
      busy = false
    }
  }
</script>

<div class="model server" data-testid="model-server">
  <div class="model-head">
    <b>Use an embedding server instead</b>
    {#if view && view.ready && !dirty}
      {#if view.inUse}
        <button type="button" data-testid="server-stop" disabled={busy} onclick={() => use(false)}>Stop using it</button>
      {:else}
        <button type="button" data-testid="server-use" disabled={busy || !view.npSupports} onclick={() => use(true)}>Use this server</button>
      {/if}
    {/if}
  </div>
  <p class="quiet">
    A server you run that speaks the OpenAI embeddings API, such as llama.cpp, Ollama, vLLM or Text Embeddings Inference.
    Note text is sent to it, so each folder is asked once before that happens.
  </p>
  <p data-testid="server-state">{serverStateLine(view)}</p>

  {#if view !== null}
    <details open={!view.ready}>
      <summary>Server settings</summary>
      <label class="field">
        <span>Server address</span>
        <input type="url" data-testid="server-base-url" placeholder="http://localhost:8080/v1" bind:value={form.baseUrl} spellcheck="false" />
      </label>
      {#if view.host && view.place}
        <p class="quiet">{view.host} is {placeWords(view.place)}.</p>
      {/if}
      <div class="field">
        <span>API token</span>
        {#if view.tokenSaved && !token}
          <div class="saved-token">
            <span data-testid="server-token-saved">A token is saved.</span>
            <button type="button" class="flat" data-testid="server-token-remove" onclick={removeToken}>Remove</button>
          </div>
        {/if}
        <input
          type="password"
          data-testid="server-token"
          autocomplete="off"
          placeholder={view.tokenSaved ? 'Type a new token to replace it' : 'Leave empty if the server needs none'}
          bind:value={token}
        />
      </div>
      <label class="field">
        <span>Model</span>
        <input data-testid="server-model" placeholder="the name the server knows" bind:value={form.model} spellcheck="false" />
      </label>
      <label class="field narrow">
        <span>Width</span>
        <input type="number" min="1" max="65535" data-testid="server-dim" bind:value={form.dim} />
      </label>
      <div class="actions">
        <button type="button" data-testid="server-test" disabled={!form.baseUrl.trim() || !form.model.trim() || testing} onclick={test}>
          {testing ? 'Testing…' : 'Test and fill in the width'}
        </button>
        {#if tested}<span class="result" class:bad={!tested.ok} data-testid="server-test-result">{tested.text}</span>{/if}
      </div>
      <p class="quiet">The test sends the word “test”, never a note.</p>
      <details>
        <summary>Prefixes</summary>
        <p class="quiet">Some models want a fixed text before each note or question, such as <code>query: </code>. Leave empty if yours does not.</p>
        <label class="field">
          <span>Before each note</span>
          <input data-testid="server-prefix-doc" bind:value={form.prefixDoc} spellcheck="false" />
        </label>
        <label class="field">
          <span>Before each question</span>
          <input data-testid="server-prefix-query" bind:value={form.prefixQuery} spellcheck="false" />
        </label>
      </details>
      {#if warning && dirty}<p class="warn" data-testid="server-reembed">{warning}</p>{/if}
      <div class="actions">
        <button type="button" class="primary" data-testid="server-save" disabled={!dirty || busy} onclick={save}>Save</button>
      </div>
    </details>
  {/if}
  {#if failure}<p class="result bad" data-testid="server-error">{failure}</p>{/if}
  {#if view?.secretError}<p class="result bad">The credential store could not be read: {view.secretError}</p>{/if}
</div>

<style>
  .model {
    padding: 10px 0;
    border-top: 1px solid var(--line);
  }
  .model p {
    margin: 4px 0 0;
  }
  .model-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .quiet {
    font-size: 0.86rem;
  }
  details {
    margin-top: 8px;
  }
  summary {
    cursor: pointer;
    margin-bottom: 8px;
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
    width: 7rem;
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
    margin: 4px 0 8px;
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
  @media (prefers-color-scheme: dark) {
    .result.bad,
    .warn {
      color: #e08a5c;
    }
  }
</style>
