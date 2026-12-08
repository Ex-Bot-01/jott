<script lang="ts">
  // Settings → Chat: how the chat behaves — whether the model may search and read by itself, whether it may change
  // notes and whether it asks first, and how far it may go before it has to answer. Where the server is and its token
  // live in Settings → Endpoints.

  import { onMount } from 'svelte'
  import * as ipc from './ipc'
  import type { ChatFailure, ChatSettings, ChatStatus, WritePolicy } from './ipc'

  let { onendpoints = () => {} }: { onendpoints?: () => void } = $props()

  let status = $state<ChatStatus | null>(null)
  let form = $state<ChatSettings | null>(null)
  let saved = $state<string | null>(null)
  let failure = $state<string | null>(null)

  const WRITES: { value: WritePolicy; label: string }[] = [
    { value: 'ask', label: 'Ask me before each change (recommended)' },
    { value: 'allow', label: 'Make changes without asking' },
    { value: 'off', label: 'Never change notes — read only' },
  ]

  /** The settings with the two newer keys filled in, so an older core's answer reads the same as a new one's. */
  function complete(settings: ChatSettings): ChatSettings {
    return { ...settings, maxRounds: settings.maxRounds ?? 24, writes: settings.writes ?? 'ask' }
  }

  function take(next: ChatStatus) {
    status = next
    form = complete(next.settings)
  }

  onMount(async () => {
    try {
      take(await ipc.chatStatus())
    } catch (e) {
      failure = (e as ChatFailure)?.message ?? String(e)
    }
  })

  const dirty = $derived(status !== null && form !== null && JSON.stringify(form) !== JSON.stringify(complete(status.settings)))

  async function save() {
    if (!form) return
    failure = null
    saved = null
    try {
      take(
        await ipc.chatSaveSettings({
          ...form,
          notesPerSearch: Number(form.notesPerSearch) || 8,
          maxRounds: Number(form.maxRounds) || 24,
        }),
      )
      saved = 'Saved.'
    } catch (e) {
      failure = (e as ChatFailure)?.message ?? String(e)
    }
  }
</script>

<fieldset class="chat-settings" data-testid="settings-chat">
  <legend>Chat</legend>
  {#if status === null || form === null}
    <p class="hint">{failure ? `The chat settings could not be read: ${failure}` : 'Reading…'}</p>
  {:else}
    <p class="hint">
      {#if status.ready}
        Answers come from <b>{status.settings.model}</b>{status.host ? ` at ${status.host}` : ''}.
      {:else}
        No chat model is set up yet.
      {/if}
      <button type="button" class="flat link" data-testid="chat-to-endpoints" onclick={onendpoints}>Change it in Endpoints</button>
    </p>

    <label class="check">
      <input type="checkbox" data-testid="chat-use-tools" bind:checked={form.useTools} />
      <span>Let the model search, read and work with the notes itself (needs a model with tool calling)</span>
    </label>

    <div class="group" role="radiogroup" aria-label="Changes to notes">
      <span class="label">Changes to notes</span>
      {#each WRITES as choice (choice.value)}
        <label class="check">
          <input
            type="radio"
            name="chat-writes"
            data-testid="chat-writes-{choice.value}"
            checked={form.writes === choice.value}
            disabled={!form.useTools}
            onchange={() => form && (form.writes = choice.value)}
          />
          <span>{choice.label}</span>
        </label>
      {/each}
      <p class="hint">
        The model can create notes, add to them and edit them. With “ask”, each change is shown in the chat with the text
        it adds or replaces, and nothing is written until you allow it.
      </p>
    </div>

    <div class="numbers">
      <label class="field">
        <span>Most steps per answer</span>
        <input type="number" min="1" max="60" data-testid="chat-max-rounds" bind:value={form.maxRounds} />
      </label>
      <label class="field">
        <span>Notes per search</span>
        <input type="number" min="1" max="20" data-testid="chat-notes-per-search" bind:value={form.notesPerSearch} />
      </label>
    </div>
    <p class="hint">A step is one round of searching, reading or writing. Sorting a long note into others takes many.</p>

    <div class="actions">
      <button type="button" class="primary" data-testid="chat-save" disabled={!dirty} onclick={save}>Save</button>
      {#if saved && !dirty}<span class="result" data-testid="chat-saved">{saved}</span>{/if}
      {#if failure}<span class="result bad" data-testid="chat-settings-error">{failure}</span>{/if}
    </div>
  {/if}
  <p class="hint">Chats are not saved.</p>
</fieldset>

<style>
  .hint {
    margin: 0 0 10px;
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.5;
  }
  .link {
    padding: 0 0 0 4px;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: inherit;
    cursor: pointer;
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: baseline;
    margin-bottom: 6px;
  }
  .group {
    margin: 12px 0 6px;
  }
  .label {
    display: block;
    font-size: 12.5px;
    color: var(--muted);
    margin-bottom: 4px;
  }
  .numbers {
    display: flex;
    gap: 16px;
    flex-wrap: wrap;
  }
  .field {
    display: grid;
    gap: 4px;
    margin-bottom: 6px;
  }
  .field > span {
    font-size: 12.5px;
    color: var(--muted);
  }
  input[type='number'] {
    width: 6rem;
    padding: 6px 8px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 6px 0 12px;
  }
  .result {
    font-size: 12.5px;
    color: var(--muted);
  }
  .result.bad {
    color: #b0552b;
  }
  @media (prefers-color-scheme: dark) {
    .result.bad {
      color: #e08a5c;
    }
  }
</style>
