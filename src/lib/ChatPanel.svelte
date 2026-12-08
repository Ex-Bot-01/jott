<script lang="ts">
  // The chat beside the note: ask about the open folder, watch the answer arrive, see what the model looked at, and
  // open any note it cites. Everything that talks to a server happens in core; this draws what core reports.

  import { onDestroy, onMount, tick } from 'svelte'
  import Icon from './Icon.svelte'
  import * as ipc from './ipc'
  import type { ChatFailure, ChatStatus, HostAsk } from './ipc'
  import type { SearchMode } from './searchSettings'
  import {
    answerApproval,
    answerEntry,
    applyEvent,
    approvalHeading,
    consentSentence,
    finishAnswer,
    segments,
    thinkingWords,
    userEntry,
    workingWords,
    type ChatEntry,
    type PendingChange,
  } from './chat'
  import { displayName } from './palette'

  let {
    folderName,
    notes,
    mode,
    onopennote,
    onsettings,
    onclose,
    onleave,
  }: {
    /** The open folder's name, or null with no folder open. */
    folderName: string | null
    /** Every note path in the folder, so a cited path can become a link. */
    notes: ReadonlySet<string>
    mode: SearchMode
    onopennote: (rel: string) => void
    onsettings: () => void
    onclose: () => void
    /** Escape in the input: hand the keyboard back to the note. */
    onleave: () => void
  } = $props()

  let status = $state<ChatStatus | null>(null)
  let statusError = $state<string | null>(null)
  let entries = $state<ChatEntry[]>([])
  let draft = $state('')
  let sending = $state(false)
  /** The question waiting for the folder's permission, and the servers it would go to. */
  let consent = $state<{ question: string; hosts: HostAsk[] } | null>(null)
  let input = $state<HTMLTextAreaElement>()
  let scroller = $state<HTMLElement>()
  let stopListening: (() => void) | null = null

  export async function refresh() {
    try {
      status = await ipc.chatStatus()
      statusError = null
    } catch (e) {
      statusError = (e as { message?: string })?.message ?? String(e)
    }
  }

  export function focusInput() {
    input?.focus()
  }

  /** Ticks once a second while an answer is being written, so the clocks beside "Thinking" and a running tool move. */
  let now = $state(Date.now())
  $effect(() => {
    if (!sending) return
    now = Date.now()
    const timer = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(timer)
  })

  onMount(() => {
    void refresh()
    void ipc.chatWarm().catch(() => {})
    void ipc
      .onChatEvent((event) => {
        entries = applyEvent(entries, event)
        void follow()
      })
      .then((stop) => (stopListening = stop))
    input?.focus()
  })

  onDestroy(() => {
    stopListening?.()
    // A closed panel cannot show a change waiting to be allowed, or the model's progress: the answer stops with it,
    // rather than waiting for a question nobody can see.
    if (sending) void ipc.chatStop().catch(() => false)
  })

  async function follow() {
    await tick()
    if (scroller) scroller.scrollTop = scroller.scrollHeight
  }

  async function send(question: string) {
    question = question.trim()
    if (!question || sending) return
    sending = true
    entries = [...entries, userEntry(question), answerEntry()]
    draft = ''
    void follow()
    try {
      const turn = await ipc.chatSend(question, mode)
      entries = finishAnswer(entries, turn)
    } catch (e) {
      const failure = e as ChatFailure
      if (failure?.kind === 'consentNeeded') {
        // Nothing was sent: take the exchange back off the screen and ask first.
        entries = entries.slice(0, -2)
        consent = { question, hosts: failure.hosts ?? [] }
      } else {
        entries = finishAnswer(entries, { failure: failure?.kind ? failure : { kind: 'failed', message: String(e) } })
        if (failure?.kind === 'notConfigured') void refresh()
      }
    } finally {
      sending = false
      void follow()
    }
  }

  async function allow() {
    if (!consent) return
    const { question, hosts } = consent
    consent = null
    await ipc.chatAllow(hosts.map((h) => h.host))
    await send(question)
  }

  function deny() {
    if (!consent) return
    draft = consent.question
    consent = null
    input?.focus()
  }

  async function stop() {
    await ipc.chatStop()
  }

  /** The person's answer to a change the model wants to make. */
  async function decide(change: PendingChange, allow: boolean, all = false) {
    entries = answerApproval(entries, change.id, allow)
    try {
      await ipc.chatApprove(change.id, allow, all)
    } catch {
      // The answer already ended; its card says so once the turn finishes.
    }
  }

  async function newChat() {
    await ipc.chatReset()
    entries = []
    consent = null
    input?.focus()
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
      event.preventDefault()
      void send(draft)
    } else if (event.key === 'Escape') {
      // The window's Escape closes the note; here it only leaves the chat.
      event.preventDefault()
      event.stopPropagation()
      onleave()
    }
  }

  /** Paragraphs, and list items written as `- ` or `1. `, each line split into text, bold, code and links. */
  function blocks(text: string): { list: boolean; lines: string[] }[] {
    const out: { list: boolean; lines: string[] }[] = []
    for (const chunk of text.split(/\n\s*\n/)) {
      const lines = chunk.split('\n').filter((l) => l.trim() !== '')
      if (lines.length === 0) continue
      const list = lines.every((l) => /^\s*([-*]|\d+[.)])\s+/.test(l))
      out.push({ list, lines: list ? lines.map((l) => l.replace(/^\s*([-*]|\d+[.)])\s+/, '')) : lines })
    }
    return out
  }

  const ready = $derived(status?.ready ?? false)
  const writing = $derived(sending)
</script>

<aside class="chat" data-testid="chat-panel" aria-label="Chat">
  <header class="head">
    <span class="title">Chat</span>
    {#if sending}<span class="spinner" data-testid="chat-busy" role="status" aria-label="The model is working"></span>{/if}
    {#if status?.settings.model}<span class="model" title="The model answering">{status.settings.model}</span>{/if}
    <span class="grow"></span>
    <button type="button" class="icon" data-testid="chat-new" title="New chat" aria-label="New chat" onclick={newChat} disabled={entries.length === 0 && !consent}>
      <Icon name="plus" />
    </button>
    <button type="button" class="icon" data-testid="chat-close" title="Close the chat (Ctrl+L)" aria-label="Close the chat" onclick={onclose}>
      <Icon name="close" />
    </button>
  </header>

  <div class="scroll" bind:this={scroller}>
    {#if folderName === null}
      <p class="empty">Open a folder to chat with its notes.</p>
    {:else if status && !ready}
      <div class="setup" data-testid="chat-setup">
        <p>Connect Jott to a model server you run, such as LM Studio, llama.cpp, Ollama or vLLM. It then answers from the notes in {folderName}.</p>
        <button type="button" class="primary" onclick={onsettings}>Set up the chat</button>
      </div>
    {:else if statusError}
      <p class="empty error">The chat settings could not be read: {statusError}</p>
    {:else if entries.length === 0 && !consent}
      <p class="empty">Ask about the notes in {folderName}. The model can search them, read them and say which ones it used.</p>
    {/if}

    {#each entries as entry (entry.id)}
      {#if entry.role === 'user'}
        <div class="entry user" data-testid="chat-entry" data-role="user">{entry.text}</div>
      {:else}
        <div class="entry answer" data-testid="chat-entry" data-role="assistant" data-state={entry.state}>
          {#if entry.steps.length > 0}
            <!-- Open while the model works, so what it is doing is in view; folded once the answer is written. -->
            <details class="steps" data-testid="chat-steps" open={entry.state === 'writing'}>
              <summary>{entry.steps.length === 1 ? entry.steps[0] : `${entry.steps.length} steps · ${entry.steps[entry.steps.length - 1]}`}</summary>
              <ul>
                {#each entry.steps as step, i (i)}<li>{step}</li>{/each}
              </ul>
            </details>
          {/if}
          {#each entry.notices as notice, i (i)}<p class="notice" data-testid="chat-notice">{notice}</p>{/each}
          {#each blocks(entry.text) as block, b (b)}
            {#if block.list}
              <ul class="md">
                {#each block.lines as line, l (l)}<li>{@render rich(line)}</li>{/each}
              </ul>
            {:else}
              <p class="md">
                {#each block.lines as line, l (l)}{#if l > 0}<br />{/if}{@render rich(line)}{/each}
              </p>
            {/if}
          {/each}
          {#each entry.approvals as change (change.id)}
            <div class="approval card" data-testid="chat-approval" data-answer={change.answer}>
              <p class="approval-head"><b>{approvalHeading(change)}</b></p>
              {#if change.removed !== null}
                <pre class="diff removed" aria-label="Text that goes away">{change.removed}</pre>
              {/if}
              <pre class="diff added" aria-label="Text that arrives">{change.added}</pre>
              {#if change.answer === 'waiting'}
                <div class="row">
                  <button type="button" class="primary" data-testid="chat-approve" onclick={() => decide(change, true)}>Allow</button>
                  <button type="button" data-testid="chat-approve-all" title="Allow this and every further change until New chat" onclick={() => decide(change, true, true)}>Allow all in this chat</button>
                  <button type="button" data-testid="chat-decline" onclick={() => decide(change, false)}>Decline</button>
                </div>
              {:else}
                <p class="notice">{change.answer === 'allowed' ? 'Allowed.' : change.answer === 'declined' ? 'Declined.' : 'Not answered before the chat stopped.'}</p>
              {/if}
            </div>
          {/each}
          {#if entry.state === 'writing'}
            <!-- Always visible while the answer is being written, whether a tool runs or the model is thinking, so a
                 long pause between steps never looks like the chat has stopped. -->
            <p class="live" data-testid="chat-working" role="status">
              <span class="spinner" aria-hidden="true"></span>
              {entry.working ? workingWords(entry.working, now) : thinkingWords(entry.since, now)}
            </p>
          {/if}
          {#if entry.state === 'stopped'}<p class="notice">Stopped.</p>{/if}
          {#if entry.state === 'failed'}<p class="error" data-testid="chat-error">{entry.error}</p>{/if}
          {#if entry.changed.length > 0}
            <div class="used" data-testid="chat-changed">
              <span>Changed:</span>
              {#each entry.changed as rel (rel)}
                <button type="button" class="link" data-testid="chat-link" data-rel={rel} title={rel} onclick={() => onopennote(rel)}>{displayName(rel)}</button>
              {/each}
            </div>
          {/if}
          {#if entry.used.length > 0}
            <div class="used" data-testid="chat-used">
              <span>Used:</span>
              {#each entry.used as rel (rel)}
                <button type="button" class="link" data-testid="chat-link" data-rel={rel} title={rel} onclick={() => onopennote(rel)}>{displayName(rel)}</button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}
    {/each}

    {#if consent && folderName}
      <div class="consent card" data-testid="chat-consent">
        <p>{consentSentence(folderName, consent.hosts)}</p>
        <div class="row">
          <button type="button" class="primary" data-testid="chat-allow" onclick={allow}>Allow</button>
          <button type="button" data-testid="chat-deny" onclick={deny}>Not now</button>
        </div>
      </div>
    {/if}
  </div>

  {#snippet rich(line: string)}
    {#each segments(line, notes) as part, i (i)}
      {#if part.kind === 'link'}
        <button type="button" class="link inline" data-testid="chat-link" data-rel={part.rel} title={part.rel} onclick={() => onopennote(part.rel)}>{part.text}</button>
      {:else if part.kind === 'code'}
        <code>{part.text}</code>
      {:else if part.kind === 'strong'}
        <strong>{part.text}</strong>
      {:else}
        {part.text}
      {/if}
    {/each}
  {/snippet}

  <footer class="compose">
    <textarea
      bind:this={input}
      bind:value={draft}
      data-testid="chat-input"
      rows="2"
      placeholder={folderName && status?.ready !== false ? 'Ask about your notes…' : ''}
      disabled={folderName === null || (status !== null && !ready)}
      {onkeydown}
    ></textarea>
    {#if writing}
      <button type="button" class="send" data-testid="chat-stop" title="Stop" onclick={stop}>Stop</button>
    {:else}
      <button type="button" class="send primary" data-testid="chat-send" title="Send (Enter)" disabled={folderName === null || (status !== null && !ready) || draft.trim() === ''} onclick={() => send(draft)}>Send</button>
    {/if}
  </footer>
</aside>

<style>
  .chat {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    border-left: 1px solid var(--line);
    background: var(--paper);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 40px;
    padding: 0 8px 0 14px;
    flex: none;
  }
  .title {
    font-weight: 600;
  }
  .model {
    color: var(--faint);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .grow {
    flex: 1;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 6px 14px 14px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .empty {
    color: var(--muted);
    margin: 18px 0 0;
    line-height: 1.55;
  }
  .setup {
    margin-top: 18px;
    display: grid;
    gap: 12px;
    justify-items: start;
    color: var(--muted);
    line-height: 1.55;
  }
  .setup p {
    margin: 0;
  }
  .entry {
    line-height: 1.6;
    overflow-wrap: anywhere;
  }
  .user {
    align-self: flex-end;
    max-width: 85%;
    padding: 7px 11px;
    border-radius: 12px 12px 4px 12px;
    background: var(--accent-soft);
    white-space: pre-wrap;
  }
  .answer .md {
    margin: 0 0 8px;
  }
  .answer ul.md {
    padding-inline-start: 1.2em;
  }
  .answer code {
    font-size: 0.92em;
    padding: 0 3px;
    border-radius: 4px;
    background: var(--hover);
  }
  .steps {
    margin-bottom: 6px;
    color: var(--faint);
    font-size: 12px;
  }
  .steps summary {
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .steps ul {
    margin: 4px 0 0;
    padding-inline-start: 1.2em;
  }
  .notice {
    margin: 0 0 6px;
    color: var(--faint);
    font-size: 12.5px;
  }
  .live {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 4px 0 6px;
    color: var(--muted);
    font-size: 12.5px;
  }
  .spinner {
    flex: none;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 2px solid color-mix(in srgb, var(--accent) 25%, transparent);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .approval {
    margin: 6px 0 8px;
    padding: 10px;
    display: grid;
    gap: 6px;
  }
  .approval p {
    margin: 0;
  }
  .approval-head {
    overflow-wrap: anywhere;
  }
  .diff {
    margin: 0;
    max-height: 220px;
    overflow: auto;
    padding: 6px 8px;
    border-radius: 6px;
    font-size: 12px;
    line-height: 1.45;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .diff.added {
    background: color-mix(in srgb, #2f9e44 12%, transparent);
  }
  .diff.removed {
    background: color-mix(in srgb, #d9480f 12%, transparent);
    text-decoration: line-through;
    text-decoration-color: color-mix(in srgb, currentColor 35%, transparent);
  }
  .approval .row {
    flex-wrap: wrap;
  }
  .error {
    margin: 0;
    color: #b0552b;
  }
  .used {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
    margin-top: 2px;
    color: var(--faint);
    font-size: 12.5px;
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font: inherit;
    cursor: pointer;
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--accent) 40%, transparent);
    text-underline-offset: 2px;
  }
  .link.inline {
    font-size: 0.95em;
  }
  .consent {
    padding: 12px;
    display: grid;
    gap: 10px;
    line-height: 1.5;
  }
  .consent p {
    margin: 0;
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .compose {
    display: flex;
    gap: 8px;
    align-items: flex-end;
    padding: 10px 12px 12px;
    border-top: 1px solid var(--line);
    flex: none;
  }
  textarea {
    flex: 1;
    min-width: 0;
    resize: none;
    max-height: 30vh;
    padding: 7px 9px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    line-height: 1.45;
  }
  textarea:focus {
    outline: 2px solid var(--accent-soft);
    border-color: var(--accent);
  }
  .send {
    flex: none;
  }
  @media (prefers-color-scheme: dark) {
    .error {
      color: #e08a5c;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spinner {
      animation-duration: 2.4s;
    }
  }
</style>
