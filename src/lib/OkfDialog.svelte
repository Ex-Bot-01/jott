<script lang="ts">
  // Convert to OKF: ask before the note leaves, wait for the model with a clock beside it, then a review. The original
  // stays on the left with the lines the new version no longer has marked; the new version on the right can be edited.
  // Only Accept writes, and only after the person says they checked it. Their `verified` event by `human:<id>`, which
  // makes the note count as reviewed by a person in OKF, is recorded only when they tick that as well. The model never can.

  import { onDestroy, onMount } from 'svelte'
  import * as ipc from './ipc'
  import type { ChatFailure, ChatStatus, OkfBundle, OkfDraft, OkfExistingConcept, OkfFiledOutcome } from './ipc'
  import { bodyWords, confirmSentence, LONG_NOTE_WORDS, missingLines, REVIEWER_KEY, shrinkWarning } from './okf'
  import { displayName } from './palette'

  let {
    rel,
    files = [],
    loadText,
    onapply,
    oncopy,
    onfiled = null,
    onendpoints,
    onclose,
  }: {
    rel: string
    /** Every file in the folder, so the note's `[[wikilinks]]` can be resolved. */
    files?: string[]
    /** The note's text as it is on disk, after any unsaved typing has been saved. */
    loadText: () => Promise<string>
    /** Replace the note with the accepted text; `reviewed` says whether the person's review was recorded. */
    onapply: (text: string, reviewed: boolean) => Promise<void>
    /** Write the accepted text to a new note beside it. */
    oncopy: (text: string, reviewed: boolean) => Promise<void>
    /** File the accepted concept into an OKF bundle, optionally archiving the raw note and updating backlinks. */
    onfiled?: ((outcome: OkfFiledOutcome, reviewed: boolean) => Promise<void>) | null
    onendpoints: () => void
    onclose: () => void
  } = $props()

  let chat = $state<ChatStatus | null>(null)
  let original = $state<string | null>(null)
  let bundles = $state<OkfBundle[]>([])
  let existingConcepts = $state<OkfExistingConcept[]>([])
  let bundle = $state('knowledge')
  let conceptPath = $state('')
  let archiveOriginal = $state(true)
  let allowOverwrite = $state(false)
  let stage = $state<'confirm' | 'working' | 'review' | 'error'>('confirm')
  let draft = $state<OkfDraft | null>(null)
  /** The new version as the person has it now, edits included. */
  let edited = $state('')
  let reviewer = $state(storedReviewer())
  let checked = $state(false)
  /** Record the person's review in `verified` too. Off by default: accepting a conversion is not the same as
   *  vouching for every fact in it. */
  let alsoReview = $state(false)
  let error = $state<string | null>(null)
  let hint = $state<string | null>(null)
  let busy = $state(false)
  let started = $state(0)
  let now = $state(Date.now())
  let dialog = $state<HTMLElement>()

  const name = $derived(displayName(rel))
  const words = $derived(original === null ? null : bodyWords(original))
  const changedByPerson = $derived(draft !== null && edited !== draft.text)
  const originalLines = $derived((original ?? '').replace(/\r\n/g, '\n').split('\n'))
  const missing = $derived(new Set(original !== null && stage === 'review' ? missingLines(original, edited) : []))
  const shrink = $derived(original !== null && stage === 'review' ? shrinkWarning(original, edited) : null)
  const canAccept = $derived(checked && (!alsoReview || reviewer.trim() !== '') && edited.trim() !== '' && !busy)
  const seconds = $derived(Math.max(0, Math.floor((now - started) / 1000)))

  const cleanBundle = $derived(bundle.trim().replace(/^\/+|\/+$/g, ''))
  const cleanConceptPath = $derived.by(() => {
    const p = conceptPath.trim().replace(/^\/+|\/+$/g, '').replace(/\\/g, '/')
    if (!p) return ''
    return p.toLowerCase().endsWith('.md') ? p : `${p}.md`
  })
  const fullTargetRel = $derived(cleanBundle && cleanConceptPath ? `${cleanBundle}/${cleanConceptPath}` : '')
  const sameAsSource = $derived(fullTargetRel !== '' && fullTargetRel.toLowerCase() === rel.toLowerCase())
  const collidingConcept = $derived(
    !sameAsSource && cleanConceptPath !== ''
      ? existingConcepts.find((c) => c.path.toLowerCase() === cleanConceptPath.toLowerCase()) ?? null
      : null,
  )
  const bundleExists = $derived(bundles.some((b) => b.rel === cleanBundle))
  const canFileIntoBundle = $derived(
    canAccept &&
      onfiled !== null &&
      cleanBundle !== '' &&
      cleanConceptPath !== '' &&
      (!collidingConcept || allowOverwrite),
  )

  function fallbackPathFor(noteRel: string): string {
    const stem = noteRel
      .split('/')
      .pop()!
      .replace(/\.md$/i, '')
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '') || 'note'
    return `notes/${stem}.md`
  }

  function storedReviewer(): string {
    try {
      return localStorage.getItem(REVIEWER_KEY) ?? ''
    } catch {
      return ''
    }
  }

  async function loadBundleConcepts(targetBundle: string) {
    const clean = targetBundle.trim().replace(/^\/+|\/+$/g, '')
    if (!clean) {
      existingConcepts = []
      return
    }
    try {
      existingConcepts = await ipc.okfBundleConcepts(clean)
    } catch {
      existingConcepts = []
    }
  }

  let timer: ReturnType<typeof setInterval> | undefined
  onMount(async () => {
    dialog?.focus()
    try {
      chat = await ipc.chatStatus()
    } catch (e) {
      error = (e as ChatFailure)?.message ?? String(e)
    }
    try {
      const found = (await ipc.okfBundles()).filter((b) => b.rel !== '')
      bundles = found
      const inside = found.find((b) => rel.startsWith(`${b.rel}/`))
      const kb = found.find((b) => b.rel === 'knowledge')
      bundle = (inside ?? kb ?? found[0])?.rel ?? 'knowledge'
      await loadBundleConcepts(bundle)
    } catch {
      bundles = []
    }
    try {
      original = await loadText()
    } catch (e) {
      error = (e as ChatFailure)?.message ?? String(e)
      stage = 'error'
    }
  })
  onDestroy(() => clearInterval(timer))

  async function convert() {
    if (original === null) return
    stage = 'working'
    error = null
    started = Date.now()
    now = started
    timer = setInterval(() => (now = Date.now()), 1000)
    try {
      original = await loadText()
      draft = await ipc.okfConvert(rel, original, files, cleanBundle || null)
      edited = draft.text
      if (draft.suggestedBundle?.trim()) {
        bundle = draft.suggestedBundle.trim()
      }
      conceptPath = draft.suggestedPath?.trim() || fallbackPathFor(rel)
      allowOverwrite = Boolean(draft.mergesExisting)
      archiveOriginal = true
      await loadBundleConcepts(bundle)
      checked = false
      stage = 'review'
    } catch (e) {
      const failure = e as ChatFailure
      if (failure?.kind === 'stopped') {
        stage = 'confirm'
      } else {
        error = failure?.message ?? String(e)
        stage = 'error'
      }
    } finally {
      clearInterval(timer)
    }
  }

  async function cancel() {
    if (stage === 'working') await ipc.okfCancel().catch(() => false)
    onclose()
  }

  /** The review holds the person's work: leaving it takes the Cancel button, not a stray click or key. */
  function leave() {
    if (stage === 'review' && (changedByPerson || checked)) {
      hint = 'Press Cancel to discard this review.'
      return
    }
    void cancel()
  }

  async function accept(how: 'apply' | 'copy') {
    if (!canAccept) return
    busy = true
    error = null
    try {
      if (how === 'apply' && (await loadText()) !== original) {
        throw new Error(`${name} changed while you were reviewing, so it was not replaced. Accept as a copy, or close this and convert it again.`)
      }
      const who = alsoReview ? reviewer.trim() : null
      const accepted = await ipc.okfAccept(edited, original ?? '', who)
      if (who) {
        try {
          localStorage.setItem(REVIEWER_KEY, who)
        } catch {
          // No storage: the id is asked again next time.
        }
      }
      await (how === 'apply' ? onapply(accepted, who !== null) : oncopy(accepted, who !== null))
      onclose()
    } catch (e) {
      error = (e as { message?: string })?.message ?? String(e)
    } finally {
      busy = false
    }
  }

  async function fileIntoBundle() {
    if (!canFileIntoBundle || !onfiled) return
    busy = true
    error = null
    try {
      if ((await loadText()) !== original) {
        throw new Error(`${name} changed while you were reviewing, so nothing was filed or archived. Close this and convert again.`)
      }
      const who = alsoReview ? reviewer.trim() : null
      if (who) {
        try {
          localStorage.setItem(REVIEWER_KEY, who)
        } catch {
          // No storage: the id is asked again next time.
        }
      }
      const draftRel =
        draft?.suggestedBundle && draft?.suggestedPath
          ? `${draft.suggestedBundle.replace(/^\/+|\/+$/g, '')}/${draft.suggestedPath.replace(/^\/+/, '')}`
          : null
      const outcome = await ipc.okfFileIntoBundle({
        sourceRel: rel,
        original: original ?? '',
        bundle: cleanBundle,
        conceptPath: cleanConceptPath,
        draftRel,
        text: edited,
        reviewer: who,
        allowOverwrite,
        archiveOriginal,
      })
      await onfiled(outcome, who !== null)
      onclose()
    } catch (e) {
      error = (e as { message?: string })?.message ?? String(e)
    } finally {
      busy = false
    }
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
  class="okf card"
  class:wide={stage === 'review'}
  role="dialog"
  aria-modal="true"
  aria-label="Convert to OKF"
  data-testid="okf-dialog"
  data-stage={stage}
  tabindex="-1"
  bind:this={dialog}
  {onkeydown}
>
  <header>
    <h2>{stage === 'review' ? `Review the OKF version of ${name}` : `Convert ${name} to OKF`}</h2>
    <button type="button" class="flat" aria-label="Close" data-testid="okf-close" onclick={leave}>Close</button>
  </header>

  {#if stage === 'confirm'}
    {#if chat === null}
      <p class="quiet">Reading the chat settings…</p>
    {:else if !chat.ready}
      <p>Converting needs a chat model. Set one up in Settings → Endpoints first.</p>
      <div class="row">
        <button type="button" class="primary" data-testid="okf-endpoints" onclick={onendpoints}>Open Endpoints</button>
        <button type="button" onclick={onclose}>Cancel</button>
      </div>
    {:else}
      <p data-testid="okf-confirm-text">{confirmSentence(name, chat.settings.model, chat.host, chat.place)}</p>
      {#if words !== null && words > LONG_NOTE_WORDS}
        <p class="warn" data-testid="okf-long">
          This note has {words} words. A small model may stop before the end; the review shows what is missing.
        </p>
      {/if}
      <div class="row">
        <button type="button" class="primary" data-testid="okf-convert" disabled={original === null} onclick={convert}>Convert</button>
        <button type="button" onclick={onclose}>Cancel</button>
      </div>
    {/if}
  {:else if stage === 'working'}
    <p class="live" role="status" data-testid="okf-working">
      <span class="spinner" aria-hidden="true"></span>
      {chat?.settings.model ?? 'The model'} is converting {name}{seconds >= 3 ? ` · ${seconds} s` : '…'}
    </p>
    <div class="row">
      <button type="button" data-testid="okf-cancel" onclick={() => void cancel()}>Cancel</button>
    </div>
  {:else if stage === 'review' && draft}
    <p class="quiet">
      Written by {draft.model}, not yet reviewed. Compare it with the original, edit it on the right where it is wrong, then
      accept it. Nothing changes before you do.
    </p>
    {#if draft.cut}
      <p class="warn" data-testid="okf-cut">The model ran out of room before it finished, so the end of the note may be missing.</p>
    {/if}
    {#if missing.size > 0}
      <p class="warn" data-testid="okf-missing">
        {missing.size === 1 ? '1 line' : `${missing.size} lines`} of the original {missing.size === 1 ? 'is' : 'are'} not in the
        new version — marked on the left. Add {missing.size === 1 ? 'it' : 'them'} back on the right, or accept only if leaving
        {missing.size === 1 ? 'it' : 'them'} out is right.
      </p>
    {:else if shrink}
      <p class="warn" data-testid="okf-shrink">{shrink}</p>
    {/if}
    {#each draft.check.errors as problem (problem)}
      <p class="warn" data-testid="okf-check-error">{problem}</p>
    {/each}
    {#each draft.check.warnings as problem (problem)}
      <p class="quiet" data-testid="okf-check-warning">{problem}</p>
    {/each}

    <div class="compare">
      <section>
        <h3>Original</h3>
        <div class="pane original" data-testid="okf-before" role="document" aria-label="The original note">
          {#each originalLines as line, i (i)}
            <div class="line" class:missing={missing.has(i)} data-missing={missing.has(i) ? 'true' : undefined} title={missing.has(i) ? 'Not in the new version' : undefined}>{line || '\u200b'}</div>
          {/each}
        </div>
      </section>
      <section>
        <h3>
          New version {changedByPerson ? '· edited by you' : `· by ${draft.model}`}
          {#if changedByPerson}<button type="button" class="flat inline" data-testid="okf-undo" onclick={() => draft && (edited = draft.text)}>Undo my edits</button>{/if}
        </h3>
        <textarea class="pane" data-testid="okf-after" spellcheck="false" aria-label="The new version, editable" bind:value={edited}></textarea>
      </section>
    </div>

    <div class="accept">
      {#if onfiled}
        <div class="dest" data-testid="okf-destination">
          <div class="dest-fields">
            <label class="dest-field">
              <span>Bundle {!bundleExists && cleanBundle ? '(will create)' : ''}</span>
              <input
                data-testid="okf-dest-bundle"
                list="okf-bundle-list"
                placeholder="knowledge"
                bind:value={bundle}
                onchange={() => void loadBundleConcepts(bundle)}
                spellcheck="false"
              />
              <datalist id="okf-bundle-list">
                {#each bundles as b (b.rel)}
                  <option value={b.rel}>{b.title ?? b.rel}</option>
                {/each}
              </datalist>
            </label>
            <label class="dest-field grow-field">
              <span>Path in bundle</span>
              <input
                data-testid="okf-dest-path"
                placeholder="meetings/call-with-anna.md"
                bind:value={conceptPath}
                spellcheck="false"
              />
            </label>
          </div>
          {#if collidingConcept}
            <label class="check merge-warn" data-testid="okf-merge-notice">
              <input type="checkbox" data-testid="okf-allow-merge" bind:checked={allowOverwrite} />
              <span>
                Update existing concept <code>{cleanBundle}/{collidingConcept.path}</code> ({collidingConcept.title})
              </span>
            </label>
          {/if}
          {#if !sameAsSource}
            <label class="check">
              <input type="checkbox" data-testid="okf-archive-original" bind:checked={archiveOriginal} />
              <span>
                Archive original <code>{rel}</code> into <code>{cleanBundle || 'knowledge'}/references/originals/</code>
                (hidden in tree, cited in <code>sources</code>, incoming links updated)
              </span>
            </label>
          {/if}
        </div>
      {/if}
      <label class="check">
        <input type="checkbox" data-testid="okf-checked" bind:checked />
        <span>I have read the new version and checked it against the original.</span>
      </label>
      <label class="check">
        <input type="checkbox" data-testid="okf-also-review" bind:checked={alsoReview} />
        <span>Also mark it as reviewed by me</span>
      </label>
      {#if alsoReview}
        <label class="who">
          <span>Reviewed by</span>
          <span class="prefix">human:</span>
          <input data-testid="okf-reviewer" placeholder="your id, e.g. crute" bind:value={reviewer} spellcheck="false" autocomplete="off" />
        </label>
        <p class="quiet">
          Adds <code>verified: {'{'} by: "human:{reviewer.trim() || '…'}", at: now {'}'}</code> to the frontmatter: in OKF,
          you vouch that its content is right.
        </p>
      {:else}
        <p class="quiet" data-testid="okf-unverified-note">
          The concept is saved as unverified, as everything a model wrote is until someone checks it. You can mark it
          reviewed later in the OKF row above the note.
        </p>
      {/if}
      <div class="row">
        {#if onfiled}
          <button
            type="button"
            class="primary"
            data-testid="okf-file-bundle"
            disabled={!canFileIntoBundle}
            onclick={() => void fileIntoBundle()}
          >
            {collidingConcept ? `Accept & merge into ${cleanBundle}/` : `Accept & file into ${cleanBundle || 'bundle'}/`}
          </button>
        {/if}
        <button type="button" class:primary={!onfiled} data-testid="okf-accept" disabled={!canAccept} onclick={() => void accept('apply')}>
          {onfiled ? `Replace ${name} in place` : `Accept and replace ${name}`}
        </button>
        <button type="button" data-testid="okf-accept-copy" disabled={!canAccept} onclick={() => void accept('copy')}>Accept as a copy</button>
        <button type="button" data-testid="okf-discard" disabled={busy} onclick={onclose}>Cancel</button>
        {#if hint}<span class="quiet" role="status">{hint}</span>{/if}
      </div>
      {#if error}<p class="error" data-testid="okf-accept-error">{error}</p>{/if}
    </div>
  {:else}
    <p class="error" data-testid="okf-error">{error ?? 'The note could not be converted.'}</p>
    <div class="row">
      {#if original !== null}<button type="button" class="primary" onclick={convert}>Try again</button>{/if}
      <button type="button" onclick={onclose}>Close</button>
    </div>
  {/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: color-mix(in srgb, #000 22%, transparent);
    z-index: 40;
  }
  .okf {
    position: fixed;
    inset: 6vh auto auto 50%;
    transform: translateX(-50%);
    width: min(44rem, 96vw);
    max-height: 88vh;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 18px 16px;
    z-index: 41;
    outline: none;
  }
  .okf.wide {
    inset: 3vh auto auto 50%;
    width: min(100rem, 98vw);
    height: 94vh;
    max-height: none;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: 1rem;
    overflow-wrap: anywhere;
  }
  h3 {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin: 0 0 6px;
    font-size: 12.5px;
    color: var(--muted);
    font-weight: 500;
  }
  p {
    margin: 0;
    line-height: 1.55;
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
  code {
    font-size: 0.92em;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .inline {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: inherit;
    cursor: pointer;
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
  .compare {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }
  .compare section {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .pane {
    flex: 1;
    min-height: 0;
    margin: 0;
    overflow: auto;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--paper);
    color: var(--ink);
    font: 12.5px/1.55 ui-monospace, SFMono-Regular, Consolas, monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  textarea.pane {
    resize: none;
  }
  textarea.pane:focus {
    outline: 2px solid var(--accent-soft);
    border-color: var(--accent);
  }
  .line.missing {
    background: color-mix(in srgb, #d9832b 18%, transparent);
    box-shadow: inset 3px 0 0 #d9832b;
    padding-inline-start: 6px;
    margin-inline-start: -6px;
  }
  .accept {
    display: grid;
    gap: 8px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }
  .dest {
    display: grid;
    gap: 6px;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: color-mix(in srgb, var(--surface) 70%, var(--paper));
    font-size: 12.5px;
  }
  .dest-fields {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: flex-end;
  }
  .dest-field {
    display: grid;
    gap: 3px;
    min-width: 11rem;
  }
  .dest-field.grow-field {
    flex: 1;
    min-width: 16rem;
  }
  .dest-field > span {
    color: var(--muted);
    font-size: 12px;
  }
  .dest-field input {
    padding: 4px 8px;
    border: 1px solid var(--line-strong);
    border-radius: 5px;
    background: var(--surface);
    color: var(--ink);
    font: 12.5px/1.4 ui-monospace, SFMono-Regular, Consolas, monospace;
  }
  .merge-warn {
    color: #b0552b;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
  }
  .who > span:first-child {
    color: var(--muted);
    margin-inline-end: 4px;
  }
  .prefix {
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    color: var(--muted);
  }
  .who input {
    width: 16rem;
    padding: 5px 8px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: baseline;
  }
  @media (max-width: 760px) {
    .compare {
      grid-template-columns: 1fr;
    }
  }
  @media (prefers-color-scheme: dark) {
    .warn,
    .error {
      color: #e08a5c;
    }
  }
  @media (forced-colors: active) {
    .line.missing {
      outline: 1px solid CanvasText;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spinner {
      animation-duration: 2.4s;
    }
  }
</style>
