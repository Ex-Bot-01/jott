<script lang="ts">
  // The OKF fields of the note on screen. A plain note shows nothing unless the person asks to make it a concept; a
  // concept shows one quiet row — type, title, trust — that opens into a form. Every change goes through core
  // (`chat/okf_fields.rs`), which edits only the lines it names, keeps every key it does not know and never touches the
  // body; the editor takes the new text like typing, so saving and undo work as they always do.

  import { untrack } from 'svelte'
  import type { FieldEdit, OkfFields, OkfSuggestion } from './ipc'

  let {
    fields,
    making = false,
    defaultTitle = '',
    reviewer = '',
    offerStamp = false,
    readonly = false,
    wikilinks = 0,
    onedit,
    onmake,
    oncancelmake,
    onreview,
    onstamp,
    ondismissstamp,
    onreviewer,
    onconvertlinks = () => {},
    onsource = null,
    onsuggestprepare = null,
    onsuggest = null,
  }: {
    fields: OkfFields | null
    /** The person chose "Add OKF fields" for the note: the make form for a plain note, the edit form for a concept. */
    making?: boolean
    defaultTitle?: string
    /** The name OKF records the person under, without `human:`. Empty until they give one. */
    reviewer?: string
    /** The concept was changed and saved: offer to record the person in `generated`. */
    offerStamp?: boolean
    readonly?: boolean
    /** How many `[[wikilinks]]` the note has; OKF readers do not follow them. */
    wikilinks?: number
    onedit: (edits: FieldEdit[]) => void
    /** `links`: also write the note's wikilinks as standard links. `verified`: also record `verified` by the person. */
    onmake: (edits: FieldEdit[], links: boolean, verified: boolean, author: string) => void
    oncancelmake: () => void
    onreview: (reviewer?: string) => void
    onstamp: (author?: string) => void
    ondismissstamp: () => void
    onreviewer: (name: string) => void
    onconvertlinks?: () => void
    /** Open an OKF `sources[].resource` entry (such as an archived original in `references/originals/`). */
    onsource?: ((resource: string) => void) | null
    /** The sentence that says where the note goes for a suggestion; throws when no chat model is set up. */
    onsuggestprepare?: (() => Promise<string>) | null
    onsuggest?: (() => Promise<OkfSuggestion>) | null
  } = $props()

  let open = $state(false)
  let showCheck = $state(false)
  let form = $state({ type: '', title: '', description: '', tags: '', status: '', resource: '' })
  let convertLinks = $state(true)
  let verifyOnMake = $state(false)
  let reviewerDraft = $state('')
  let suggestStage = $state<'idle' | 'confirm' | 'working'>('idle')
  let suggestText = $state('')
  let suggestError = $state<string | null>(null)

  $effect(() => {
    reviewerDraft = reviewer
  })

  const cleanReviewer = $derived(reviewerDraft.trim().replace(/^human:/, '').trim())

  function commitReviewer(): string {
    if (cleanReviewer !== reviewer) onreviewer(cleanReviewer)
    return cleanReviewer
  }

  const TIER_WORD = {
    unverified: 'unverified',
    'machine-confirmed': 'machine-checked',
    'human-reviewed': 'reviewed by a person',
  } as const

  /** Fill the form from what the file says whenever it is opened, or the make form from the note's name. A note that
   *  already is a concept opens its edit form instead. */
  $effect(() => {
    if (making && fields?.concept) {
      untrack(() => {
        if (!open) startEditing()
        oncancelmake()
      })
    } else if (making) {
      form = { type: '', title: defaultTitle, description: '', tags: '', status: '', resource: '' }
      convertLinks = true
      verifyOnMake = false
      suggestStage = 'idle'
      suggestError = null
    }
  })

  async function askSuggest() {
    if (!onsuggestprepare) return
    suggestError = null
    try {
      suggestText = await onsuggestprepare()
      suggestStage = 'confirm'
    } catch (e) {
      suggestError = (e as { message?: string })?.message ?? String(e)
    }
  }

  async function runSuggest() {
    if (!onsuggest) return
    suggestStage = 'working'
    suggestError = null
    try {
      const s = await onsuggest()
      // Only empty fields are filled: what the person already typed wins.
      form = {
        ...form,
        type: form.type.trim() || s.type,
        title: form.title.trim() && form.title !== defaultTitle ? form.title : s.title || form.title,
        description: form.description.trim() || s.description,
        tags: form.tags.trim() || s.tags.join(', '),
      }
    } catch (e) {
      suggestError = (e as { message?: string })?.message ?? String(e)
    } finally {
      suggestStage = 'idle'
    }
  }

  function startEditing() {
    if (!fields) return
    form = {
      type: fields.type ?? '',
      title: fields.title ?? '',
      description: fields.description ?? '',
      tags: fields.tags.join(', '),
      status: fields.status ?? '',
      resource: fields.resource ?? '',
    }
    open = !open
  }

  const tagList = (text: string) =>
    text
      .split(',')
      .map((t) => t.trim().replace(/^#/, ''))
      .filter(Boolean)

  /** Only what the person changed, so an untouched key keeps its exact spelling in the file. */
  function changed(): FieldEdit[] {
    const f = fields
    const edits: FieldEdit[] = []
    const text = (key: FieldEdit['key'], now: string, was: string | null) => {
      if (now.trim() !== (was ?? '')) edits.push({ key, value: now.trim() === '' ? null : now.trim() })
    }
    text('type', form.type, f?.type ?? null)
    text('title', form.title, f?.title ?? null)
    text('description', form.description, f?.description ?? null)
    const tags = tagList(form.tags)
    if (tags.join('\u0000') !== (f?.tags ?? []).join('\u0000')) edits.push({ key: 'tags', value: tags.length ? tags : null })
    text('status', form.status, f?.status ?? null)
    text('resource', form.resource, f?.resource ?? null)
    return edits
  }

  function apply() {
    const edits = changed()
    if (edits.length > 0) onedit(edits)
    open = false
  }

  function make() {
    if (form.type.trim() === '') return
    const who = commitReviewer()
    if (verifyOnMake && who === '') return
    onmake(changed(), wikilinks > 0 && convertLinks, verifyOnMake, who)
  }

  function review() {
    const who = commitReviewer()
    if (who) onreview(who)
    else if (!open) startEditing()
  }

  function stamp() {
    const who = commitReviewer()
    if (who) onstamp(who)
  }

  const tierSummary = $derived.by(() => {
    if (!fields) return ''
    const current = fields.verified.filter((v) => v.current)
    const currentHumans = current.filter((v) => v.by.startsWith('human:'))
    if (fields.tier === 'human-reviewed' && currentHumans.length > 0) {
      const more = currentHumans.length > 1 ? ` (+${currentHumans.length - 1})` : ''
      return `verified by ${currentHumans[0].by}${more}`
    }
    if (fields.tier === 'machine-confirmed' && current.length > 0) {
      const more = current.length > 1 ? ` (+${current.length - 1})` : ''
      const before = fields.reviewedBeforeChange ? ' · reviewed before the last change' : ''
      return `machine-checked · ${current[0].by}${more}${before}`
    }
    return `${TIER_WORD[fields.tier]}${fields.reviewedBeforeChange ? ' · reviewed before the last change' : ''}`
  })

  const tierTitle = $derived.by(() => {
    if (!fields) return ''
    if (fields.verified.length === 0) return 'Not verified yet (no verified entries in frontmatter).'
    return fields.verified
      .map((v) => `${v.by} · ${v.at} (${v.current ? 'current' : 'before last change'})`)
      .join('\n')
  })

  const checkWord = $derived.by(() => {
    if (!fields) return ''
    const { errors, warnings } = fields.check
    if (errors.length > 0) return `${errors.length} problem${errors.length === 1 ? '' : 's'}`
    if (warnings.length > 0) return `valid · ${warnings.length} warning${warnings.length === 1 ? '' : 's'}`
    return 'valid OKF'
  })
</script>

{#snippet nameField(hint?: string)}
  <label class="field wide">
    <span>Your name in OKF <small>{hint ?? 'used for generated and verified — written as human:<name>'}</small></span>
    <input
      data-testid="okf-reviewer"
      placeholder="for example jsmith — written as human:jsmith"
      value={reviewerDraft}
      oninput={(event) => (reviewerDraft = (event.currentTarget as HTMLInputElement).value)}
      onchange={() => commitReviewer()}
    />
  </label>
{/snippet}

{#snippet formFields(required: boolean)}
  <label class="field">
    <span>Type{required ? ' *' : ''}</span>
    <input data-testid="okf-type" placeholder="Meeting Notes, Playbook, Reference…" bind:value={form.type} required={required} />
  </label>
  <label class="field">
    <span>Title</span>
    <input data-testid="okf-title" bind:value={form.title} />
  </label>
  <label class="field wide">
    <span>Description <small>one sentence: what this is and when to use it</small></span>
    <input data-testid="okf-description" bind:value={form.description} />
  </label>
  <label class="field">
    <span>Tags <small>comma-separated</small></span>
    <input data-testid="okf-tags" bind:value={form.tags} />
  </label>
  <label class="field">
    <span>Status</span>
    <select data-testid="okf-status" bind:value={form.status}>
      <option value="">—</option>
      <option value="draft">draft</option>
      <option value="stable">stable</option>
      <option value="deprecated">deprecated</option>
    </select>
  </label>
  <label class="field wide">
    <span>Resource <small>the address of what this describes, if it is a thing</small></span>
    <input data-testid="okf-resource" bind:value={form.resource} />
  </label>
{/snippet}

{#if making && !fields?.concept}
  <form class="okf making" data-testid="okf-make" onsubmit={(event) => (event.preventDefault(), make())}>
    <p class="lead">
      Make this note an OKF concept. Jott adds OKF frontmatter at the top; the text below it is not changed.
    </p>
    {#if onsuggest}
      <div class="suggest">
        {#if suggestStage === 'confirm'}
          <p data-testid="okf-suggest-text">{suggestText}</p>
          <button type="button" class="primary" data-testid="okf-suggest-send" onclick={() => void runSuggest()}>Send</button>
          <button type="button" onclick={() => (suggestStage = 'idle')}>Cancel</button>
        {:else if suggestStage === 'working'}
          <span class="note" role="status" data-testid="okf-suggest-working">Asking the model…</span>
        {:else}
          <button type="button" data-testid="okf-suggest" title="Fill the empty fields with the chat model's suggestion" onclick={() => void askSuggest()}>Suggest with AI</button>
        {/if}
        {#if suggestError}<p class="problem" data-testid="okf-suggest-error">{suggestError}</p>{/if}
      </div>
    {/if}
    <div class="grid">
      {@render formFields(true)}
      <div class="provenance wide" data-testid="okf-make-provenance">
        {@render nameField('used for generated (created by) and verified — never guessed from your computer')}
        <p class="note" data-testid="okf-make-generated-preview">
          {#if cleanReviewer}
            <code>generated</code>: <code>{'{'} by: "human:{cleanReviewer}", at: now {'}'}</code>
          {:else}
            <code>generated</code>: omitted while blank. Enter your name above to record <code>human:&lt;name&gt;</code>.
          {/if}
        </p>
        <label class="tick">
          <input type="checkbox" data-testid="okf-make-verify" bind:checked={verifyOnMake} />
          <span>
            Also mark as verified (<code>verified</code>){#if cleanReviewer} — writes <code>{'{'} by: "human:{cleanReviewer}", at: now {'}'}</code>{/if}.
          </span>
        </label>
        {#if verifyOnMake && !cleanReviewer}
          <p class="problem" data-testid="okf-make-verify-need-name">Enter your name above to record <code>verified: human:&lt;name&gt;</code>.</p>
        {:else if !verifyOnMake}
          <p class="note">Starts unverified (no <code>verified</code> entry). You can mark it verified anytime from the OKF bar.</p>
        {/if}
      </div>
      {#if wikilinks > 0}
        <label class="tick wide">
          <input type="checkbox" data-testid="okf-make-links" bind:checked={convertLinks} />
          <span>
            Turn {wikilinks === 1 ? 'the [[wikilink]]' : `the ${wikilinks} [[wikilinks]]`} into standard links. OKF readers do not
            follow [[wikilinks]]; nothing else in the text changes.
          </span>
        </label>
      {/if}
    </div>
    <div class="actions">
      <button type="submit" class="primary" data-testid="okf-make-confirm" disabled={form.type.trim() === '' || (verifyOnMake && cleanReviewer === '')}>Make OKF concept</button>
      <button type="button" onclick={oncancelmake}>Cancel</button>
    </div>
  </form>
{:else if fields?.concept}
  <section class="okf" data-testid="okf-panel">
    <div class="row">
      <span class="badge">OKF</span>
      <span class="kind" data-testid="okf-kind">{fields.type}</span>
      {#if fields.title}<span class="title">{fields.title}</span>{/if}
      {#if fields.generated}
        <span class="meta" data-testid="okf-generated-summary" title="generated: {fields.generated.by} at {fields.generated.at}">
          created by {fields.generated.by}
        </span>
      {/if}
      <span class="tier" data-tier={fields.tier} data-testid="okf-tier" title={tierTitle}>
        {tierSummary}
      </span>
      {#if fields.stale}
        <span class="warn" data-testid="okf-stale" title="stale_after: {fields.staleAfter}">stale</span>
      {/if}
      <button
        type="button"
        class="chip"
        data-testid="okf-check"
        data-level={fields.check.errors.length > 0 ? 'error' : fields.check.warnings.length > 0 ? 'warning' : 'ok'}
        aria-expanded={showCheck}
        title="What Jott's OKF check found in this note"
        disabled={fields.check.errors.length + fields.check.warnings.length === 0}
        onclick={() => (showCheck = !showCheck)}>{checkWord}</button>
      {#if onsource && (fields.sources?.length ?? 0) > 0}
        {#each fields.sources as src, idx (`${src.resource}:${idx}`)}
          <button
            type="button"
            class="chip"
            data-testid="okf-source-link"
            title="Open original source ({src.resource})"
            onclick={() => onsource(src.resource)}
          >source: {src.title || src.id || src.resource.split('/').pop() || src.resource}</button>
        {/each}
      {/if}
      <span class="grow"></span>
      {#if !readonly}
        {#if wikilinks > 0}
          <button type="button" data-testid="okf-convert-links" title="Write the note's [[wikilinks]] as standard Markdown links, which OKF readers follow" onclick={onconvertlinks}>
            Convert {wikilinks} wikilink{wikilinks === 1 ? '' : 's'}
          </button>
        {/if}
        <button
          type="button"
          data-testid="okf-review"
          disabled={fields.check.errors.length > 0}
          title="Record that you read this and it is right (verified: human:you, now)"
          onclick={review}>Mark verified</button>
        <button type="button" data-testid="okf-edit" aria-expanded={open} onclick={startEditing}>{open ? 'Close' : 'Edit fields'}</button>
      {/if}
    </div>

    {#if showCheck && !open}
      <div class="findings" data-testid="okf-findings">
        {#each fields.check.errors as error, i (i)}<p class="problem">{error}</p>{/each}
        {#each fields.check.warnings as warning, i (i)}<p class="note">{warning}</p>{/each}
      </div>
    {/if}

    {#if offerStamp && !readonly}
      <div class="row offer" data-testid="okf-stamp-offer">
        <span>You changed this concept. Record yourself as who changed it last{cleanReviewer ? ` (human:${cleanReviewer})` : ''}? A review older than this change then stops counting.</span>
        {#if !reviewer}{@render nameField()}{/if}
        <button type="button" class="primary" data-testid="okf-stamp" disabled={!cleanReviewer} onclick={stamp}>Record</button>
        <button type="button" data-testid="okf-stamp-dismiss" onclick={ondismissstamp}>Not now</button>
      </div>
    {/if}

    {#if open}
      <form class="grid" onsubmit={(event) => (event.preventDefault(), apply())}>
        {@render formFields(true)}
        <div class="provenance wide" data-testid="okf-provenance">
          {@render nameField()}
          <div class="prov-row">
            <div class="prov-info">
              <span class="prov-label"><code>generated</code> <small>created / last changed by</small></span>
              <span class="prov-val" data-testid="okf-generated">
                {#if fields.generated}
                  <strong>{fields.generated.by}</strong>
                  <span class="stamp">{fields.generated.at}</span>
                {:else}
                  <span class="empty">Not recorded</span>
                {/if}
              </span>
            </div>
            {#if !readonly}
              <button
                type="button"
                data-testid="okf-stamp-inline"
                disabled={!cleanReviewer}
                title={cleanReviewer ? `Write generated: { by: "human:${cleanReviewer}", at: now }. Reviews older than this change become history.` : 'Enter your name above first'}
                onclick={stamp}>Update generated</button>
            {/if}
          </div>
          <div class="prov-row">
            <div class="prov-info">
              <span class="prov-label"><code>verified</code> <small>who verified this concept</small></span>
              {#if fields.verified.length > 0}
                <ul class="events" data-testid="okf-verified-list">
                  {#each fields.verified as v, idx (`${v.by}:${v.at}:${idx}`)}
                    <li data-testid="okf-verified-item" data-current={v.current ? 'true' : 'false'}>
                      <strong>{v.by}</strong>
                      <span class="stamp">{v.at}</span>
                      <span class="ev-state" data-current={v.current ? 'true' : 'false'}>
                        {v.current ? 'current' : 'before last change'}
                      </span>
                    </li>
                  {/each}
                </ul>
              {:else}
                <span class="empty" data-testid="okf-verified-empty">Not verified yet</span>
              {/if}
            </div>
            {#if !readonly}
              <button
                type="button"
                data-testid="okf-review-inline"
                disabled={!cleanReviewer || fields.check.errors.length > 0}
                title={cleanReviewer ? `Append verified: { by: "human:${cleanReviewer}", at: now } and keep earlier entries as history.` : 'Enter your name above first'}
                onclick={review}>Mark verified</button>
            {/if}
          </div>
        </div>
        {#if fields.otherKeys.length > 0}
          <p class="kept wide">Also in the frontmatter, kept as written: {fields.otherKeys.join(', ')}.</p>
        {/if}
        {#each fields.check.errors as error, i (i)}<p class="problem wide">{error}</p>{/each}
        {#each fields.check.warnings as warning, i (i)}<p class="note wide">{warning}</p>{/each}
        <div class="actions wide">
          <button type="submit" class="primary" data-testid="okf-apply" disabled={form.type.trim() === ''}>Apply</button>
          <button type="button" onclick={() => (open = false)}>Cancel</button>
        </div>
      </form>
    {/if}
  </section>
{/if}

<style>
  .okf {
    padding: 6px 12px;
    border-bottom: 1px solid var(--line);
    background: color-mix(in srgb, var(--accent) 5%, var(--paper));
    font-size: 12.5px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-height: 1.75rem;
  }
  .offer {
    margin-top: 4px;
    padding-top: 6px;
    border-top: 1px dashed var(--line);
  }
  .badge {
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--accent);
    color: var(--paper);
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.04em;
  }
  .kind {
    font-weight: 600;
  }
  .title {
    color: var(--muted);
  }
  .meta {
    color: var(--muted);
    font-size: 11.5px;
  }
  .provenance {
    display: grid;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: color-mix(in srgb, var(--surface) 75%, var(--paper));
  }
  .prov-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px dashed var(--line);
  }
  .prov-info {
    display: grid;
    gap: 4px;
    min-width: 0;
  }
  .prov-label {
    color: var(--muted);
  }
  .prov-label small {
    color: var(--faint);
  }
  .prov-val {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px;
  }
  .events {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 3px;
  }
  .events li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px;
  }
  .stamp {
    color: var(--muted);
    font-family: var(--mono, ui-monospace, monospace);
    font-size: 11.5px;
  }
  .empty {
    color: var(--faint);
    font-style: italic;
  }
  .ev-state {
    padding: 0 6px;
    border-radius: 999px;
    font-size: 11px;
    border: 1px solid var(--line-strong);
    color: var(--muted);
  }
  .ev-state[data-current='true'] {
    border-color: color-mix(in srgb, #2f8f5b 60%, transparent);
    color: #2f8f5b;
  }
  .tier {
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid var(--line-strong);
    color: var(--muted);
  }
  .tier[data-tier='human-reviewed'] {
    border-color: color-mix(in srgb, #2f8f5b 60%, transparent);
    color: #2f8f5b;
  }
  .warn {
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, #b8863b 20%, transparent);
  }
  button.chip {
    height: auto;
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid color-mix(in srgb, #2f8f5b 50%, transparent);
    background: none;
    color: #2f8f5b;
  }
  button.chip:disabled {
    opacity: 1;
  }
  button.chip[data-level='warning'] {
    border-color: color-mix(in srgb, #b8863b 60%, transparent);
    color: #9a6c25;
  }
  button.chip[data-level='error'] {
    border-color: transparent;
    background: color-mix(in srgb, #b04a3b 18%, transparent);
    color: #b04a3b;
  }
  .findings {
    display: grid;
    gap: 3px;
    margin: 4px 0 2px;
  }
  .suggest {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-bottom: 4px;
  }
  .suggest p {
    flex-basis: 100%;
    margin: 0;
    color: var(--muted);
  }
  .tick {
    display: flex;
    gap: 6px;
    align-items: baseline;
    color: var(--muted);
  }
  .tick input {
    height: auto;
  }
  .grow {
    flex: 1;
  }
  .lead {
    margin: 2px 0 8px;
    color: var(--muted);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px 12px;
    margin: 8px 0 4px;
  }
  .field {
    display: grid;
    gap: 2px;
  }
  .wide {
    grid-column: 1 / -1;
  }
  .field span {
    color: var(--muted);
  }
  .field small {
    color: var(--faint);
  }
  input,
  select {
    height: 1.8rem;
    padding: 0 0.5rem;
    border: 1px solid var(--line-strong);
    border-radius: 5px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }
  .actions {
    display: flex;
    gap: 6px;
  }
  button {
    height: 1.75rem;
    padding: 0 0.7rem;
    border: 1px solid var(--line-strong);
    border-radius: 5px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }
  button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--paper);
  }
  button:disabled {
    opacity: 0.5;
  }
  .kept,
  .note,
  .problem {
    margin: 0;
    color: var(--muted);
  }
  .problem {
    color: #b04a3b;
  }
</style>
