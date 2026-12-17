<script lang="ts">
  // Import as OKF: documents are read on this machine, sent to the chat model after the person says where they go, and
  // come back as proposed concepts. Jott writes the frontmatter, the sources and the footnote definitions itself and
  // checks every number the model wrote against the document it cites. The person reviews and edits each concept;
  // only Import writes, only new files, and everything imported is unverified until someone reviews it.

  import { onDestroy, onMount } from 'svelte'
  import * as ipc from './ipc'
  import type { ChatFailure, ChatStatus, OkfBundle, OkfProposal, OkfRead, OkfWritten } from './ipc'
  import { importSentence } from './okf'

  let {
    current = null,
    onbundle,
    onendpoints,
    onwritten,
    onclose,
  }: {
    /** The open note, so the bundle it is in is chosen first. */
    current?: string | null
    /** Open the bundle dialog to create one. */
    onbundle: () => void
    onendpoints: () => void
    onwritten: (written: OkfWritten) => Promise<void> | void
    onclose: () => void
  } = $props()

  interface Row {
    path: string
    text: string
    original: string
    take: boolean
    errors: string[]
    warnings: string[]
    grounding: string[]
    exists: boolean
    open: boolean
  }

  let stage = $state<'sources' | 'confirm' | 'working' | 'review'>('sources')
  let bundles = $state<OkfBundle[] | null>(null)
  let bundle = $state('')
  let files = $state<string[]>([])
  let urls = $state('')
  let reads = $state<OkfRead[]>([])
  let chat = $state<ChatStatus | null>(null)
  let proposal = $state<OkfProposal | null>(null)
  let rows = $state<Row[]>([])
  let busy = $state(false)
  let error = $state<string | null>(null)
  let hint = $state<string | null>(null)
  let started = $state(0)
  let now = $state(Date.now())
  let dialog = $state<HTMLElement>()
  let timer: ReturnType<typeof setInterval> | undefined

  const message = (e: unknown) => (e as { message?: string })?.message ?? String(e)
  const sources = $derived(reads.flatMap((r) => (r.source ? [r.source] : [])))
  const urlList = $derived(
    urls
      .split(/\s+/)
      .map((u) => u.trim())
      .filter((u) => /^https?:\/\//i.test(u)),
  )
  const chosen = $derived(rows.filter((r) => r.take))
  const seconds = $derived(Math.max(0, Math.floor((now - started) / 1000)))
  const fileName = (path: string) => path.slice(Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1)

  onMount(async () => {
    dialog?.focus()
    try {
      bundles = await ipc.okfBundles()
      const mine = bundles.find((b) => current !== null && b.rel !== '' && current.startsWith(`${b.rel}/`))
      bundle = (mine ?? bundles[0])?.rel ?? ''
    } catch (e) {
      error = message(e)
      bundles = []
    }
  })
  onDestroy(() => clearInterval(timer))

  async function addFiles() {
    const picked = await ipc.pickImportFiles()
    files = [...new Set([...files, ...picked])]
  }

  async function read() {
    busy = true
    error = null
    try {
      reads = await ipc.okfImportRead($state.snapshot(files), urlList)
      chat = await ipc.chatStatus()
      stage = 'confirm'
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }

  async function propose() {
    stage = 'working'
    error = null
    started = Date.now()
    now = started
    timer = setInterval(() => (now = Date.now()), 1000)
    try {
      proposal = await ipc.okfImportPropose(bundle, $state.snapshot(sources))
      rows = proposal.concepts.map((c) => ({
        path: c.path,
        text: c.text,
        original: c.text,
        take: c.check.errors.length === 0 && !c.exists,
        errors: c.check.errors,
        warnings: c.check.warnings,
        grounding: c.grounding,
        exists: c.exists,
        open: false,
      }))
      if (rows[0]) rows[0].open = true
      stage = 'review'
    } catch (e) {
      const failure = e as ChatFailure
      stage = 'confirm'
      if (failure?.kind !== 'stopped') error = failure?.message ?? String(e)
    } finally {
      clearInterval(timer)
    }
  }

  async function write() {
    if (chosen.length === 0) return
    busy = true
    error = null
    try {
      const written = await ipc.okfImportWrite(
        bundle,
        chosen.map((r) => ({ path: r.path.trim(), text: r.text })),
        $state.snapshot(sources),
      )
      await onwritten(written)
      onclose()
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }

  async function cancel() {
    if (stage === 'working') await ipc.okfCancel().catch(() => false)
    onclose()
  }

  /** A review holds the person's edits: leaving it takes the Cancel button, not a stray click or key. */
  function leave() {
    if (stage === 'review' && rows.some((r) => r.text !== r.original)) {
      hint = 'Press Cancel to discard this import.'
      return
    }
    void cancel()
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      leave()
    }
  }
</script>

<div class="scrim" role="presentation" onclick={leave}></div>
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="sheet card"
  class:wide={stage === 'review'}
  role="dialog"
  aria-modal="true"
  aria-label="Import as OKF"
  data-testid="okf-import-dialog"
  data-stage={stage}
  tabindex="-1"
  bind:this={dialog}
  {onkeydown}
>
  <header>
    <h2>Import as OKF</h2>
    <button type="button" class="flat" data-testid="okf-import-close" onclick={leave}>Close</button>
  </header>

  {#if stage === 'sources'}
    {#if bundles === null}
      <p class="quiet">Looking for bundles…</p>
    {:else if bundles.length === 0}
      <p>Concepts are imported into an OKF bundle: a folder with its own index.md and log.md. This folder has none yet.</p>
      <div class="row">
        <button type="button" class="primary" data-testid="okf-import-new-bundle" onclick={onbundle}>Create a bundle…</button>
        <button type="button" onclick={onclose}>Cancel</button>
      </div>
    {:else}
      <label class="field">
        <span>Into the bundle</span>
        <select data-testid="okf-import-bundle" bind:value={bundle}>
          {#each bundles as b (b.rel)}<option value={b.rel}>{b.title ?? b.rel} ({b.rel || 'this folder'})</option>{/each}
        </select>
      </label>
      <div class="field">
        <span>Documents <small>Markdown, text, HTML, Word, PowerPoint, Excel, PDF with text (no OCR)</small></span>
        {#if files.length > 0}
          <ul class="list" data-testid="okf-import-files">
            {#each files as file (file)}
              <li>
                <span title={file}>{fileName(file)}</span>
                <button type="button" class="flat" aria-label="Remove {fileName(file)}" onclick={() => (files = files.filter((f) => f !== file))}>Remove</button>
              </li>
            {/each}
          </ul>
        {/if}
        <div class="row"><button type="button" data-testid="okf-import-add" onclick={() => void addFiles()}>Add files…</button></div>
      </div>
      <label class="field">
        <span>Web pages <small>one address per line; Jott fetches each page itself</small></span>
        <textarea data-testid="okf-import-urls" rows="2" placeholder="https://…" bind:value={urls}></textarea>
      </label>
      <p class="quiet">Reading happens on this computer. Nothing is sent to a model before you confirm the next step.</p>
      <div class="row">
        <button type="button" class="primary" data-testid="okf-import-read" disabled={busy || files.length + urlList.length === 0} onclick={() => void read()}>
          {busy ? 'Reading…' : 'Read'}
        </button>
        <button type="button" onclick={onclose}>Cancel</button>
      </div>
    {/if}
  {:else if stage === 'confirm'}
    <ul class="list" data-testid="okf-import-reads">
      {#each reads as r (r.input)}
        <li data-ok={r.source !== null}>
          {#if r.source}
            <span><b>{r.source.title ?? r.source.fileName}</b> <span class="quiet">{r.source.kind} · {r.source.markdown.length.toLocaleString()} characters</span></span>
            {#each r.source.warnings as w, i (i)}<span class="warn">{w}</span>{/each}
          {:else}
            <span><b>{fileName(r.input)}</b> <span class="warn">{r.error}</span></span>
          {/if}
        </li>
      {/each}
    </ul>
    {#if sources.length === 0}
      <p class="warn">Nothing could be read.</p>
      <div class="row"><button type="button" onclick={() => (stage = 'sources')}>Back</button></div>
    {:else if chat && !chat.ready}
      <p>Importing needs a chat model. Set one up in Settings → Endpoints first.</p>
      <div class="row">
        <button type="button" class="primary" onclick={onendpoints}>Open Endpoints</button>
        <button type="button" onclick={() => (stage = 'sources')}>Back</button>
      </div>
    {:else if chat}
      <p data-testid="okf-import-confirm-text">{importSentence(sources.length, chat.settings.model, chat.host, chat.place)}</p>
      <div class="row">
        <button type="button" class="primary" data-testid="okf-import-send" onclick={() => void propose()}>Send</button>
        <button type="button" onclick={() => (stage = 'sources')}>Back</button>
      </div>
    {/if}
  {:else if stage === 'working'}
    <p class="live" role="status" data-testid="okf-import-working">
      <span class="spinner" aria-hidden="true"></span>
      {chat?.settings.model ?? 'The model'} is reading {sources.length === 1 ? 'the document' : `${sources.length} documents`}{seconds >= 3 ? ` · ${seconds} s` : '…'}
    </p>
    <div class="row"><button type="button" data-testid="okf-import-cancel" onclick={() => void cancel()}>Cancel</button></div>
  {:else if proposal}
    <p class="quiet">
      Written by {proposal.model} from the documents, not yet reviewed. Check each concept against its document, edit it
      where it is wrong, and untick what you do not want. Imported concepts are unverified until someone reviews them.
    </p>
    {#each proposal.problems as p, i (i)}<p class="warn" data-testid="okf-import-problem">{p}</p>{/each}
    {#each proposal.warnings as w, i (i)}<p class="quiet">{w}</p>{/each}
    {#if rows.length === 0}
      <p>The model proposed no concepts.</p>
    {/if}
    <div class="concepts">
      {#each rows as row, i (i)}
        <section class="concept" data-testid="okf-import-concept">
          <div class="row">
            <input type="checkbox" aria-label="Import {row.path}" data-testid="okf-import-take" bind:checked={row.take} />
            <code class="where">{bundle ? `${bundle}/` : ''}</code>
            <input class="path" aria-label="Path in the bundle" data-testid="okf-import-path" bind:value={row.path} />
            {#if row.exists}<span class="warn">already exists: give it another path</span>{/if}
            {#if row.errors.length > 0}<span class="chip bad">{row.errors.length} problem{row.errors.length === 1 ? '' : 's'}</span>{/if}
            {#if row.grounding.length > 0}<span class="chip warnchip" data-testid="okf-import-grounding">{row.grounding.length} unsupported</span>{/if}
            {#if row.text !== row.original}<span class="quiet">edited</span>{/if}
            <span class="grow"></span>
            <button type="button" class="flat" aria-expanded={row.open} onclick={() => (row.open = !row.open)}>{row.open ? 'Hide' : 'Show'}</button>
          </div>
          {#if row.open}
            {#each row.errors as e, j (j)}<p class="warn">{e}</p>{/each}
            {#each row.grounding as g, j (j)}<p class="warn">{g}</p>{/each}
            {#each row.warnings as w, j (j)}<p class="quiet">{w}</p>{/each}
            <textarea class="pane" spellcheck="false" aria-label="The concept, editable" data-testid="okf-import-text" bind:value={row.text}></textarea>
          {/if}
        </section>
      {/each}
    </div>
    <div class="row">
      <button type="button" class="primary" data-testid="okf-import-write" disabled={busy || chosen.length === 0} onclick={() => void write()}>
        Import {chosen.length} concept{chosen.length === 1 ? '' : 's'}
      </button>
      <button type="button" disabled={busy} onclick={onclose}>Cancel</button>
      {#if hint}<span class="quiet" role="status">{hint}</span>{/if}
    </div>
  {/if}

  {#if error}<p class="error" data-testid="okf-import-error">{error}</p>{/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: color-mix(in srgb, #000 22%, transparent);
    z-index: 40;
  }
  .sheet {
    position: fixed;
    inset: 7vh auto auto 50%;
    transform: translateX(-50%);
    width: min(44rem, 96vw);
    max-height: 86vh;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 18px 16px;
    z-index: 41;
    outline: none;
  }
  .sheet.wide {
    inset: 3vh auto auto 50%;
    width: min(80rem, 98vw);
    max-height: 94vh;
  }
  header,
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  header {
    justify-content: space-between;
  }
  h2 {
    margin: 0;
    font-size: 1rem;
  }
  p {
    margin: 0;
    line-height: 1.5;
  }
  .grow {
    flex: 1;
  }
  .quiet {
    color: var(--muted);
    font-size: 12.5px;
  }
  .warn {
    color: #b0552b;
    font-size: 12.5px;
  }
  .error {
    color: #b0552b;
  }
  .field {
    display: grid;
    gap: 4px;
    font-size: 12.5px;
  }
  .field > span {
    color: var(--muted);
  }
  small {
    color: var(--faint);
  }
  select,
  input.path,
  textarea {
    padding: 4px 8px;
    border: 1px solid var(--line-strong);
    border-radius: 5px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }
  .list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
  }
  .list li {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    align-items: baseline;
  }
  .concepts {
    display: grid;
    gap: 8px;
  }
  .concept {
    display: grid;
    gap: 6px;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  .where {
    color: var(--muted);
    font-size: 12px;
  }
  input.path {
    min-width: 18rem;
    flex: 1;
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    font-size: 12.5px;
  }
  .chip {
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 12px;
  }
  .chip.bad {
    background: color-mix(in srgb, #b04a3b 18%, transparent);
    color: #b04a3b;
  }
  .chip.warnchip {
    background: color-mix(in srgb, #b8863b 20%, transparent);
  }
  .pane {
    min-height: 18rem;
    resize: vertical;
    font: 12.5px/1.55 ui-monospace, SFMono-Regular, Consolas, monospace;
  }
  .live {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--muted);
  }
  .spinner {
    width: 14px;
    height: 14px;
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
  @media (prefers-color-scheme: dark) {
    .warn,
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
