<script lang="ts">
  // Cluster loose vault notes into an OKF bundle: choose which unconverted notes outside bundles to send, confirm the
  // model host, review and edit the proposed clustered concepts and subfolder paths, then write them into the bundle
  // while archiving cited raw notes under `<bundle>/references/originals/*.md.txt` and updating vault backlinks.

  import { onDestroy, onMount } from 'svelte'
  import * as ipc from './ipc'
  import type {
    ChatFailure,
    ChatStatus,
    OkfBundle,
    OkfClusterProposal,
    OkfClusterWritten,
    OkfLooseNote,
  } from './ipc'
  import { clusterSentence, REVIEWER_KEY } from './okf'

  let {
    current = null,
    onendpoints,
    onwritten,
    onclose,
  }: {
    current?: string | null
    onendpoints: () => void
    onwritten: (written: OkfClusterWritten) => Promise<void> | void
    onclose: () => void
  } = $props()

  interface NoteChoice {
    note: OkfLooseNote
    take: boolean
  }

  interface ConceptRow {
    path: string
    title: string
    sourceRels: string[]
    text: string
    original: string
    take: boolean
    allowOverwrite: boolean
    mergesExisting: boolean
    errors: string[]
    warnings: string[]
    grounding: string[]
    open: boolean
  }

  let stage = $state<'select' | 'confirm' | 'working' | 'review'>('select')
  let bundles = $state<OkfBundle[] | null>(null)
  let bundle = $state('knowledge')
  let noteChoices = $state<NoteChoice[]>([])
  let chat = $state<ChatStatus | null>(null)
  let proposal = $state<OkfClusterProposal | null>(null)
  let rows = $state<ConceptRow[]>([])
  let archiveOriginals = $state(true)
  let alsoReview = $state(false)
  let reviewer = $state(storedReviewer())
  let busy = $state(false)
  let error = $state<string | null>(null)
  let hint = $state<string | null>(null)
  let started = $state(0)
  let now = $state(Date.now())
  let dialog = $state<HTMLElement>()
  let timer: ReturnType<typeof setInterval> | undefined

  const message = (e: unknown) => (e as { message?: string })?.message ?? String(e)
  const cleanBundle = $derived(bundle.trim().replace(/^\/+|\/+$/g, ''))
  const bundleExists = $derived((bundles ?? []).some((b) => b.rel === cleanBundle))
  const selectedNotes = $derived(noteChoices.filter((c) => c.take).map((c) => c.note))
  const chosen = $derived(rows.filter((r) => r.take))
  const canWrite = $derived(
    !busy &&
      cleanBundle !== '' &&
      chosen.length > 0 &&
      (!alsoReview || reviewer.trim() !== '') &&
      chosen.every((r) => !r.mergesExisting || r.allowOverwrite),
  )
  const seconds = $derived(Math.max(0, Math.floor((now - started) / 1000)))

  function storedReviewer(): string {
    try {
      return localStorage.getItem(REVIEWER_KEY) ?? ''
    } catch {
      return ''
    }
  }

  onMount(async () => {
    dialog?.focus()
    try {
      const [foundBundles, loose] = await Promise.all([ipc.okfBundles(), ipc.okfLooseNotes()])
      const nonRoot = foundBundles.filter((b) => b.rel !== '')
      bundles = nonRoot
      const mine = nonRoot.find((b) => current !== null && current.startsWith(`${b.rel}/`))
      const kb = nonRoot.find((b) => b.rel === 'knowledge')
      bundle = (mine ?? kb ?? nonRoot[0])?.rel ?? 'knowledge'
      // Today's active daily task sheet stays unticked unless the person explicitly includes it.
      noteChoices = loose.map((note) => ({
        note,
        take: !note.isTodayDaily,
      }))
    } catch (e) {
      error = message(e)
      bundles = []
    }
  })
  onDestroy(() => clearInterval(timer))

  function selectAll(on: boolean) {
    noteChoices = noteChoices.map((c) => ({ ...c, take: on }))
  }

  async function nextToConfirm() {
    if (selectedNotes.length === 0 || !cleanBundle) return
    busy = true
    error = null
    try {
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
      proposal = await ipc.okfClusterPropose(
        cleanBundle,
        selectedNotes.map((n) => n.rel),
      )
      rows = proposal.concepts.map((c, idx) => ({
        path: c.path,
        title: c.title,
        sourceRels: c.sourceRels,
        text: c.text,
        original: c.text,
        take: c.check.errors.length === 0,
        allowOverwrite: c.mergesExisting,
        mergesExisting: c.mergesExisting,
        errors: c.check.errors,
        warnings: c.check.warnings,
        grounding: c.grounding,
        open: idx === 0,
      }))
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
    if (!canWrite) return
    busy = true
    error = null
    try {
      const who = alsoReview ? reviewer.trim() : null
      if (who) {
        try {
          localStorage.setItem(REVIEWER_KEY, who)
        } catch {
          // Ignore unavailable storage.
        }
      }
      const written = await ipc.okfClusterWrite(
        cleanBundle,
        chosen.map((r) => ({
          path: r.path.trim(),
          text: r.text,
          sourceRels: $state.snapshot(r.sourceRels),
          allowOverwrite: r.allowOverwrite,
        })),
        archiveOriginals,
        who,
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

  function leave() {
    if (stage === 'review' && rows.some((r) => r.text !== r.original)) {
      hint = 'Press Cancel to discard these clustered drafts.'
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
  aria-label="Cluster notes into OKF bundle"
  data-testid="okf-cluster-dialog"
  data-stage={stage}
  tabindex="-1"
  bind:this={dialog}
  {onkeydown}
>
  <header>
    <h2>Cluster loose notes into an OKF bundle</h2>
    <button type="button" class="flat" data-testid="okf-cluster-close" onclick={leave}>Close</button>
  </header>

  {#if stage === 'select'}
    {#if bundles === null}
      <p class="quiet">Scanning notes and bundles…</p>
    {:else}
      <p class="quiet">
        The chat model groups your loose notes into topic subfolders inside an OKF bundle, merges notes that cover the
        same topic, and archives the raw originals into <code>references/originals/</code> so they are cited without
        duplicating search results.
      </p>
      <label class="field">
        <span>Target bundle {!bundleExists && cleanBundle ? '(will create index.md and log.md)' : ''}</span>
        <input
          class="path"
          data-testid="okf-cluster-bundle"
          list="okf-cluster-bundle-list"
          placeholder="knowledge"
          bind:value={bundle}
          spellcheck="false"
        />
        <datalist id="okf-cluster-bundle-list">
          {#each bundles as b (b.rel)}
            <option value={b.rel}>{b.title ?? b.rel}</option>
          {/each}
        </datalist>
      </label>

      {#if noteChoices.length === 0}
        <p class="quiet" data-testid="okf-cluster-empty">
          Every Markdown note in this folder is already inside an OKF bundle.
        </p>
        <div class="row">
          <button type="button" onclick={onclose}>Close</button>
        </div>
      {:else}
        <div class="row">
          <span class="quiet">{selectedNotes.length} of {noteChoices.length} loose note{noteChoices.length === 1 ? '' : 's'} selected</span>
          <span class="grow"></span>
          <button type="button" class="flat" onclick={() => selectAll(true)}>Select all</button>
          <button type="button" class="flat" onclick={() => selectAll(false)}>Clear</button>
        </div>
        <ul class="notes-list" data-testid="okf-cluster-notes">
          {#each noteChoices as choice (choice.note.rel)}
            <li>
              <label class="note-row">
                <input
                  type="checkbox"
                  data-testid="okf-cluster-note-check"
                  data-rel={choice.note.rel}
                  bind:checked={choice.take}
                />
                <b>{choice.note.title}</b>
                <code class="quiet">{choice.note.rel}</code>
                <span class="quiet">{choice.note.words} words</span>
                {#if choice.note.isTodayDaily}<span class="chip">today</span>{/if}
                {#if choice.note.isConcept}<span class="chip">OKF</span>{/if}
              </label>
            </li>
          {/each}
        </ul>
        <div class="row">
          <button
            type="button"
            class="primary"
            data-testid="okf-cluster-next"
            disabled={busy || selectedNotes.length === 0 || cleanBundle === ''}
            onclick={() => void nextToConfirm()}
          >
            Continue…
          </button>
          <button type="button" onclick={onclose}>Cancel</button>
        </div>
      {/if}
    {/if}
  {:else if stage === 'confirm'}
    {#if chat && !chat.ready}
      <p>Clustering needs a chat model. Set one up in Settings → Endpoints first.</p>
      <div class="row">
        <button type="button" class="primary" data-testid="okf-cluster-endpoints" onclick={onendpoints}>Open Endpoints</button>
        <button type="button" onclick={() => (stage = 'select')}>Back</button>
      </div>
    {:else if chat}
      <p data-testid="okf-cluster-confirm-text">
        {clusterSentence(selectedNotes.length, cleanBundle || 'knowledge', chat.settings.model, chat.host, chat.place)}
      </p>
      <div class="row">
        <button type="button" class="primary" data-testid="okf-cluster-send" onclick={() => void propose()}>Cluster notes</button>
        <button type="button" onclick={() => (stage = 'select')}>Back</button>
        <button type="button" onclick={onclose}>Cancel</button>
      </div>
    {/if}
  {:else if stage === 'working'}
    <p class="live" role="status" data-testid="okf-cluster-working">
      <span class="spinner" aria-hidden="true"></span>
      {chat?.settings.model ?? 'The model'} is clustering {selectedNotes.length} note{selectedNotes.length === 1 ? '' : 's'}{seconds >= 3 ? ` · ${seconds} s` : '…'}
    </p>
    <div class="row">
      <button type="button" data-testid="okf-cluster-cancel" onclick={() => void cancel()}>Cancel</button>
    </div>
  {:else if stage === 'review' && proposal}
    <p class="quiet">
      Proposed by {proposal.model}. Review each concept and subfolder path; untick any you do not want written yet.
    </p>
    {#each proposal.problems as p, i (i)}<p class="warn" data-testid="okf-cluster-problem">{p}</p>{/each}
    {#each proposal.warnings as w, i (i)}<p class="quiet">{w}</p>{/each}
    <div class="concepts">
      {#each rows as row, i (i)}
        <section class="concept" data-testid="okf-cluster-concept">
          <div class="row">
            <input type="checkbox" aria-label="Write {row.path}" data-testid="okf-cluster-take" bind:checked={row.take} />
            <span class="where">{cleanBundle}/</span>
            <input class="path grow" aria-label="Path in the bundle" data-testid="okf-cluster-path" bind:value={row.path} spellcheck="false" />
            {#if row.mergesExisting}<span class="chip warnchip">merges existing</span>{/if}
            {#if row.errors.length > 0}<span class="chip bad">{row.errors.length} error{row.errors.length === 1 ? '' : 's'}</span>{/if}
            {#if row.grounding.length > 0}<span class="chip warnchip" data-testid="okf-cluster-grounding">{row.grounding.length} unsupported</span>{/if}
            <button type="button" class="flat" onclick={() => (row.open = !row.open)}>{row.open ? 'Hide' : 'Edit'}</button>
          </div>
          {#if row.sourceRels.length > 0}
            <p class="quiet">From: {row.sourceRels.join(', ')}</p>
          {/if}
          {#if row.mergesExisting}
            <label class="tick">
              <input type="checkbox" data-testid="okf-cluster-overwrite" bind:checked={row.allowOverwrite} />
              <span>Allow updating existing concept <code>{cleanBundle}/{row.path}</code></span>
            </label>
          {/if}
          {#if row.open}
            {#each row.errors as e (e)}<p class="warn">{e}</p>{/each}
            {#each row.warnings as w (w)}<p class="quiet">{w}</p>{/each}
            {#each row.grounding as g (g)}<p class="warn">{g}</p>{/each}
            <textarea class="pane" spellcheck="false" aria-label="The clustered concept, editable" data-testid="okf-cluster-text" bind:value={row.text}></textarea>
          {/if}
        </section>
      {/each}
    </div>

    <div class="footer-opts">
      <label class="tick">
        <input type="checkbox" data-testid="okf-cluster-archive" bind:checked={archiveOriginals} />
        <span>
          Archive cited raw notes into <code>{cleanBundle}/references/originals/</code> (hidden in tree, backlinks updated; uncited notes stay untouched)
        </span>
      </label>
      <label class="tick">
        <input type="checkbox" data-testid="okf-cluster-also-review" bind:checked={alsoReview} />
        <span>Also mark accepted concepts as reviewed by me</span>
      </label>
      {#if alsoReview}
        <label class="who">
          <span>Reviewed by</span>
          <span class="prefix">human:</span>
          <input data-testid="okf-cluster-reviewer" placeholder="your id, e.g. crute" bind:value={reviewer} spellcheck="false" autocomplete="off" />
        </label>
      {/if}
    </div>

    <div class="row">
      <button type="button" class="primary" data-testid="okf-cluster-write" disabled={!canWrite} onclick={() => void write()}>
        Write {chosen.length} concept{chosen.length === 1 ? '' : 's'} to {cleanBundle}/
      </button>
      <button type="button" data-testid="okf-cluster-discard" disabled={busy} onclick={onclose}>Cancel</button>
      {#if hint}<span class="quiet" role="status">{hint}</span>{/if}
    </div>
  {/if}

  {#if error}<p class="error" data-testid="okf-cluster-error">{error}</p>{/if}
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
    width: min(46rem, 96vw);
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
    width: min(82rem, 98vw);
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
  .warn,
  .error {
    color: #b0552b;
    font-size: 12.5px;
  }
  .field {
    display: grid;
    gap: 4px;
    font-size: 12.5px;
  }
  .field > span {
    color: var(--muted);
  }
  input.path,
  textarea {
    padding: 4px 8px;
    border: 1px solid var(--line-strong);
    border-radius: 5px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }
  .notes-list {
    margin: 0;
    padding: 6px 8px;
    list-style: none;
    display: grid;
    gap: 5px;
    max-height: 40vh;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--paper);
  }
  .note-row {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 10px;
    font-size: 13px;
    cursor: pointer;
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
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
  }
  .chip {
    padding: 1px 6px;
    border: 1px solid var(--line);
    border-radius: 99px;
    font-size: 11.5px;
    color: var(--muted);
  }
  .warnchip {
    color: #b0552b;
    border-color: color-mix(in srgb, #b0552b 45%, var(--line));
  }
  .bad {
    color: #b42318;
    border-color: color-mix(in srgb, #b42318 45%, var(--line));
  }
  .pane {
    min-height: 15rem;
    font: 12.5px/1.5 ui-monospace, SFMono-Regular, Consolas, monospace;
    background: var(--paper);
  }
  .footer-opts {
    display: grid;
    gap: 6px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
    font-size: 12.5px;
  }
  .tick {
    display: flex;
    gap: 8px;
    align-items: baseline;
    font-size: 12.5px;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
  }
  .prefix {
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    color: var(--muted);
  }
  .who input {
    width: 14rem;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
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
    .error,
    .warnchip {
      color: #e09b6b;
    }
    .bad {
      color: #f28b82;
    }
  }
</style>
