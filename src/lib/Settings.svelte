<script lang="ts">
  // The window's search choices — engine, word beginnings, reranking — and the one permission, in one panel.
  //
  // It exists because the tester could not find them: "a settings menu to show this, so it isn't hidden" — a toggle
  // beside the search box is discoverable until you want the *other* setting, and after that there was nothing at all.
  // The rules themselves live in `searchSettings` and `consentHelp`, both tested; this file only asks.

  import { modeSentence, type SearchMode } from './searchSettings'
  import { cardClipboard, panelLines, type ConsentFacts } from './consentHelp'
  import { meaningsNotice } from './searchState'
  import { manualSteps, rerankerSummary, topNAccepted, topNValue } from './rerankStatus'
  import { embeddingRow, rerankerRow, type ModelRow } from './models'
  import type { EmbeddingModelStatus, RerankerStatus } from './ipc'
  import type { HistoryStatus } from './ipc'
  import type { HistoryAction } from './history'
  import HistorySection from './HistorySection.svelte'
  import ChatSection from './ChatSection.svelte'
  import EndpointsSection from './EndpointsSection.svelte'
  import About from './About.svelte'
  import type { AboutInfo } from './ipc'
  import { openUrl } from '@tauri-apps/plugin-opener'
  import { EDITOR_DEFAULTS, MODE_LABEL, MODE_TITLE, VIEW_MODES, type EditorSettings } from './editorMode'

  let {
    mode,
    prefix,
    rerank,
    reranker = null,
    rerankerInstalling = false,
    embedding = null,
    ondownload = () => {},
    oncancel = () => {},
    vectors,
    cardFacts,
    /** True while the read that fills `cardFacts` is in flight. Without it, "no lines yet" cannot be told apart from
     *  "np's settings are complete", and the panel said *Reading…* forever — including after a read that had nothing
     *  to report, which is the state where somebody most wants to know it finished. */
    embeddingsLoading = false,
    consentBusy = false,
    onmode,
    onprefix,
    onrerank,
    onrerankinstall,
    ontopn,
    onconsent,
    history = null,
    vaultOpen = true,
    historyBusy = false,
    historyError = null,
    onhistory = () => {},
    about = null,
    aboutLoading = false,
    onDiagnostics,
    section = null,
    folderName = null,
    onendpointschanged = () => {},
    editor = EDITOR_DEFAULTS,
    oneditor = () => {},
    reviewer = '',
    onreviewer = () => {},
    onClose,
  }: {
    mode: SearchMode
    prefix: boolean
    /** Whether a second step reorders the top results with note-processor's ranking model. */
    rerank: boolean
    /** The ranking model's standing for this folder; `null` until asked. */
    reranker?: RerankerStatus | null
    rerankerInstalling?: boolean
    /** The embedding model's standing for this folder; `null` until asked. */
    embedding?: EmbeddingModelStatus | null
    /** Settings → Models' buttons. Downloads start here and nowhere else. */
    ondownload?: (which: 'embedding' | 'reranker') => void
    oncancel?: (which: 'embedding' | 'reranker') => void
    /** What np said about vectors in the last search: `null` when nobody has searched yet, which is not the same as
     *  "no vectors" and must not be shown as such. */
    vectors: boolean | null
    /** Embeddings as core reads them, plus whatever np answered to the button. `null` while that is still in flight. */
    cardFacts: ConsentFacts | null
    embeddingsLoading?: boolean
    consentBusy?: boolean
    onmode: (mode: SearchMode) => void
    onprefix: (on: boolean) => void
    onrerank: (on: boolean) => void
    onrerankinstall: () => void
    ontopn: (n: number) => void
    onconsent: (granted: boolean) => void
    /** Versions and sync for the open folder; `null` until core has answered. */
    history?: HistoryStatus | null
    vaultOpen?: boolean
    historyBusy?: boolean
    historyError?: string | null
    onhistory?: (action: HistoryAction) => void
    about?: AboutInfo | null
    aboutLoading?: boolean
    onDiagnostics?: () => void
    /** The section to show first, e.g. `about` when the panel was opened as About. */
    section?: string | null
    /** The open folder's name, for the endpoint sentences that say where its notes would go. */
    folderName?: string | null
    /** Endpoints were saved: the window re-reads what depends on them. */
    onendpointschanged?: () => void
    /** How notes are shown, and the toolbar (`editorMode.ts`). */
    editor?: EditorSettings
    oneditor?: (next: Partial<EditorSettings>) => void
    /** The name OKF records the person under, without `human:`. */
    reviewer?: string
    onreviewer?: (name: string) => void
    onClose: () => void
  } = $props()

  const SECTIONS = [
    { id: 'endpoints', label: 'Endpoints' },
    { id: 'search', label: 'Search' },
    { id: 'editor', label: 'Editor' },
    { id: 'models', label: 'Local models' },
    { id: 'chat', label: 'Chat' },
    { id: 'versions', label: 'Versions' },
    { id: 'about', label: 'About' },
  ]
  /** Names other parts of the window still open the panel with, from before sections were merged. */
  const ALIASES: Record<string, string> = { ranking: 'search', embeddings: 'models' }
  let current = $state('search')
  let body = $state<HTMLElement | undefined>()

  /** One section at a time, so each one has the whole panel rather than a share of one long scroll. */
  function show(id: string) {
    current = ALIASES[id] ?? id
    if (body) body.scrollTop = 0
  }

  $effect(() => {
    if (section) show(section)
  })

  const MODES: SearchMode[] = ['keyword', 'hybrid', 'semantic']
  // The copy affordance moved here from the card. That card used to carry key names, a block of TOML to paste and a
  // link into note-processor's tracker for somebody whose only decision was whether meaning search should work; this
  // panel is the surface that *does* carry the detail, so it keeps the way to get the text off the screen.
  let copied = $state(false)
  let copyFailed = $state(false)

  async function copyEmbeddings() {
    if (cardFacts === null) return
    copied = false
    try {
      await navigator.clipboard.writeText(cardClipboard(cardFacts))
      copied = true
      copyFailed = false
    } catch {
      // The clipboard refused. The text still has to leave this window somehow, so it goes below the button.
      copyFailed = true
    }
  }
  const notice = $derived(meaningsNotice(vectors))
  const embeddingsLines = $derived(cardFacts ? panelLines(cardFacts) : [])
  const rerankSummary = $derived(rerankerSummary(reranker, rerank, rerankerInstalling))
  const modelRows = $derived<ModelRow[]>([embeddingRow(embedding), rerankerRow(reranker, rerankerInstalling)])
  const ACTION_WORDS: Record<'download' | 'cancel' | 'retry', string> = {
    download: 'Download',
    cancel: 'Cancel',
    retry: 'Try again',
  }
  function act(row: ModelRow) {
    if (row.action === 'cancel') oncancel(row.which)
    else if (row.action !== null) ondownload(row.which)
  }
  // The field holds what is typed; np's value is only written when it is one np accepts.
  let topNDraft = $state<number | null>(null)
  const topNShown = $derived(topNDraft ?? topNValue(reranker))
  const topNValid = $derived(topNAccepted(topNShown))

  function commitTopN() {
    if (topNDraft === null || !topNValid || topNDraft === topNValue(reranker)) return
    ontopn(topNDraft)
    topNDraft = null
  }

  let panel = $state<HTMLElement | undefined>()
  $effect(() => {
    // Focus the panel rather than leaving it on the body: this opens from a keystroke, and a person who presses
    // Escape next expects the key to land somewhere inside what just appeared.
    panel?.focus()
  })
</script>

<div class="settings-scrim" role="presentation" onclick={onClose}></div>

<!-- `div` rather than `section`: Svelte's a11y check rightly refuses an interactive role on a landmark element, and
     About uses the same shape. -->
<div
  class="settings"
  role="dialog"
  aria-modal="true"
  aria-label="Settings"
  data-testid="settings"
  tabindex="-1"
  bind:this={panel}
>
  <header>
    <h2>Settings</h2>
    <button type="button" data-testid="close-settings" onclick={onClose}>Close</button>
  </header>

  <div class="layout">
  <nav aria-label="Settings sections">
    {#each SECTIONS as entry (entry.id)}
      <button type="button" class="flat" class:on={current === entry.id} data-testid="settings-nav-{entry.id}" onclick={() => show(entry.id)}>{entry.label}</button>
    {/each}
  </nav>
  <div class="body" bind:this={body}>

  {#if current === 'endpoints'}
    <div data-section="endpoints">
      <EndpointsSection {folderName} onchanged={onendpointschanged} />
    </div>
  {/if}

  {#if current === 'search'}
  <fieldset data-section="search">
    <legend>How search matches</legend>
    {#each MODES as choice (choice)}
      <label class="mode">
        <input
          type="radio"
          name="search-mode"
          checked={choice === mode}
          data-testid="mode-{choice}"
          onchange={() => onmode(choice)}
        />
        <span>{modeSentence(choice)}</span>
      </label>
    {/each}
    {#if notice !== null}
      <!-- Said once, under the choice it warns about, from np's own `vectors` fact. Without it a person picks
           "meanings only", gets nothing, and reasonably concludes their notes are wrong. -->
      <p class="warn" data-testid="settings-notice">{notice}</p>
    {/if}
    <label class="prefix">
      <input type="checkbox" checked={prefix} data-testid="settings-prefix" onchange={() => onprefix(!prefix)} />
      <span>Match word beginnings — “grand” finds grandmother</span>
    </label>
  </fieldset>

  <fieldset data-testid="settings-rerank" data-section="ranking">
    <legend>Reranking</legend>
    <label class="prefix">
      <input type="checkbox" checked={rerank} data-testid="settings-rerank-toggle" onchange={() => onrerank(!rerank)} />
      <span>
        After each search, reorder the top results with note-processor’s ranking model. Which notes match does not
        change — only their order. The list appears at once and is reordered a few seconds later.
      </span>
    </label>
    <p class="quiet" data-testid="rerank-status">{rerankSummary.line}</p>
    {#if rerankSummary.manual || rerankSummary.retry}
      <div class="buttons">
        <button type="button" data-testid="rerank-to-models" onclick={() => show('models')}>Go to Local models</button>
      </div>
    {/if}
    <details class="advanced">
      <summary>Advanced</summary>
      <label class="topn">
        <span>Results the ranking model reorders</span>
        <input
          type="number"
          min="1"
          max="64"
          step="1"
          data-testid="rerank-topn"
          value={topNShown}
          aria-invalid={!topNValid}
          oninput={(e) => (topNDraft = e.currentTarget.valueAsNumber)}
          onchange={commitTopN}
        />
      </label>
      <p class="quiet">
        {#if topNValid}
          Default {reranker?.topNDefault ?? 5}. More results cost more time per search — about a quarter of a second
          each. Saved as <code>[search] rerank_top_n</code> in note-processor’s settings{reranker?.configPath ? ` (${reranker.configPath})` : ''}.
        {:else}
          note-processor accepts a whole number from 1 to 64.
        {/if}
      </p>
    </details>
  </fieldset>
  {/if}

  {#if current === 'editor'}
  <fieldset data-section="editor" data-testid="settings-editor">
    <legend>How notes are shown</legend>
    {#each VIEW_MODES as choice (choice)}
      <label class="mode">
        <input
          type="radio"
          name="view-mode"
          checked={choice === editor.mode}
          data-testid="view-{choice}"
          onchange={() => oneditor({ mode: choice })}
        />
        <span>{MODE_TITLE[choice].replace(/ \(Ctrl\+Shift\+E\)$/, '')}</span>
      </label>
    {/each}
    <p class="quiet">
      The same for every note, and switched from the bar above the note or with Ctrl+Shift+E for {MODE_LABEL.reading}.
      The file is plain markdown in every mode.
    </p>
    <label class="prefix">
      <input type="checkbox" checked={editor.toolbar} data-testid="settings-toolbar" onchange={() => oneditor({ toolbar: !editor.toolbar })} />
      <span>Show the formatting toolbar above the note</span>
    </label>
    <label class="prefix">
      <input type="checkbox" checked={editor.lineNumbers} data-testid="settings-line-numbers" onchange={() => oneditor({ lineNumbers: !editor.lineNumbers })} />
      <span>Line numbers in Source and Split</span>
    </label>
  </fieldset>

  <fieldset data-section="okf">
    <legend>Open Knowledge Format</legend>
    <label class="topn">
      <span>Your name in OKF</span>
      <input
        data-testid="settings-reviewer"
        placeholder="for example ana"
        value={reviewer}
        onchange={(e) => onreviewer(e.currentTarget.value)}
      />
    </label>
    <p class="quiet">
      Written as <code>human:{reviewer || 'name'}</code> when you mark a concept as reviewed or record that you changed it.
      Jott never guesses it from your login.
    </p>
  </fieldset>
  {/if}

  {#if current === 'models'}
  <fieldset data-testid="settings-models" data-section="models">
    <legend>Local models</legend>
    <p class="quiet">
      Both run on this computer, and neither is downloaded until you press its button. Each is stored with this folder’s
      index by note-processor.
    </p>
    <p class="quiet">
      Prefer a server for embeddings?
      <button type="button" class="flat inline" data-testid="models-to-endpoints" onclick={() => show('endpoints')}>Set one up in Endpoints</button>
    </p>
    {#each modelRows as row (row.which)}
      <div class="model" data-testid="model-{row.which}" data-ready={row.ready}>
        <div class="model-head">
          <b>{row.title}</b>
          {#if row.action !== null}
            <button
              type="button"
              class:primary={row.action === 'download' && row.which === 'embedding'}
              data-testid="model-{row.which}-{row.action}"
              onclick={() => act(row)}>{ACTION_WORDS[row.action]}</button
            >
          {/if}
        </div>
        <p class="quiet">{row.role}</p>
        <p data-testid="model-{row.which}-state">{row.state}</p>
        {#if row.progress}
          {#if row.progress.total}
            <progress value={row.progress.done} max={row.progress.total}></progress>
          {:else}
            <progress></progress>
          {/if}
        {/if}
      </div>
    {/each}
    {#if reranker && reranker.supported && reranker.present !== true && reranker.busy === null}
      <details class="advanced" open={reranker.error !== null}>
        <summary>Download the ranking model with your browser instead</summary>
        <!-- The by-hand path, for when note-processor cannot fetch the file itself (a proxy that inspects TLS is the
             case measured so far). np checks the chosen file against its pinned digest before it accepts it. -->
        <ol class="lines" data-testid="rerank-manual">
          {#each manualSteps(reranker) as step}<li>{step}</li>{/each}
        </ol>
        <input class="url" readonly value={reranker.manual.url} aria-label="Download address" onfocus={(e) => e.currentTarget.select()} />
        <p class="quiet digest">SHA-256 {reranker.manual.sha256}</p>
        <div class="buttons">
          <button type="button" data-testid="rerank-open-url" onclick={() => void openUrl(reranker.manual.url).catch(() => {})}>
            Open the download in the browser
          </button>
          <button type="button" data-testid="rerank-install" disabled={rerankerInstalling} onclick={onrerankinstall}>
            Choose the downloaded file…
          </button>
        </div>
      </details>
    {/if}
  </fieldset>

  <fieldset data-section="embeddings">
    <legend>What note-processor has recorded</legend>
    {#if embeddingsLines.length > 0}
      <ul class="lines" data-testid="settings-embeddings">
        {#each embeddingsLines as line}<li>{line}</li>{/each}
      </ul>
    {:else if embeddingsLoading}
      <p class="quiet">Reading what note-processor has recorded…</p>
    {:else}
      <!-- Nothing to report is its own answer. It used to be drawn as a read still in flight, which stated a state
           no fact supported — and was what the panel said whenever the read had failed too. -->
      <p class="quiet" data-testid="settings-embeddings">
        Jott has not been able to read note-processor’s settings this session; nothing here has changed them.
      </p>
    {/if}
    {#if copyFailed}
      <textarea
        readonly
        rows="6"
        aria-label="Embeddings settings to copy"
        data-testid="copy-fallback"
        onfocus={(e) => e.currentTarget.select()}>{cardFacts ? cardClipboard(cardFacts) : ''}</textarea>
    {/if}
    <div class="buttons">
      <button type="button" data-testid="copy-embeddings" onclick={() => void copyEmbeddings()}>
        {copied ? 'Copied' : 'Copy these settings'}
      </button>
      <button
        type="button"
        data-testid="embeddings-revoke"
        disabled={consentBusy}
        onclick={() => onconsent(false)}
        title="Asks note-processor to switch embeddings off and keeps Jott's download guardrail down."
      >
        Keep it keyword-only
      </button>
    </div>
  </fieldset>
  {/if}

  {#if current === 'chat'}
    <div data-section="chat">
      <ChatSection onendpoints={() => show('endpoints')} />
    </div>
  {/if}

  {#if current === 'versions'}
    <div data-section="versions">
      <HistorySection status={history} {vaultOpen} busy={historyBusy} error={historyError} {onhistory} />
    </div>
  {/if}

  {#if current === 'about'}
  <fieldset data-section="about">
    <legend>About</legend>
    <About inline info={about} loading={aboutLoading} {onDiagnostics} />
  </fieldset>
  {/if}
  </div>
  </div>
</div>
<style>
  .settings-scrim {
    position: fixed;
    inset: 0;
    background: color-mix(in srgb, #000 22%, transparent);
    z-index: 40;
  }

  .settings {
    position: fixed;
    inset: 5vh auto auto 50%;
    transform: translateX(-50%);
    width: min(62rem, 96vw);
    height: min(48rem, 90vh);
    display: flex;
    flex-direction: column;
    background: var(--surface);
    color: var(--ink);
    border-radius: 12px;
    box-shadow: var(--shadow);
    z-index: 41;
    outline: none;
  }

  .settings header {
    padding: 12px 14px 10px 18px;
    border-bottom: 1px solid var(--line);
  }

  .layout {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 12rem 1fr;
  }

  nav {
    display: grid;
    align-content: start;
    gap: 2px;
    padding: 10px 8px;
    border-right: 1px solid var(--line);
    background: var(--side);
    border-bottom-left-radius: 12px;
  }

  nav button {
    text-align: start;
    padding: 6px 10px;
    border: 0;
    border-radius: 6px;
    background: none;
  }

  nav button:hover {
    background: var(--hover);
  }

  nav button.on {
    background: var(--selected);
    font-weight: 500;
  }

  .body {
    overflow-y: auto;
    padding: 4px 28px 28px;
  }

  .inline {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: inherit;
    cursor: pointer;
  }

  .settings header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.6rem;
  }

  .settings h2 {
    margin: 0;
    font-size: 1rem;
  }

  fieldset,
  .body :global(fieldset) {
    border: 0;
    margin: 0;
    padding: 18px 0 14px;
    border-bottom: 1px solid var(--line);
    min-width: 0;
  }

  legend,
  .body :global(legend) {
    float: left;
    width: 100%;
    padding: 0 0 8px;
    font-size: 14px;
    font-weight: 600;
  }

  legend + :global(*) {
    clear: both;
  }

  .mode,
  .prefix {
    display: flex;
    gap: 0.45rem;
    align-items: baseline;
    margin: 0.3rem 0;
  }

  .warn {
    color: var(--warn-ink, inherit);
    font-size: 0.84rem;
    margin: 0.5rem 0 0;
  }

  .lines {
    margin: 0.2rem 0 0.6rem;
    padding-left: 1.1rem;
    font-size: 0.86rem;
  }

  .buttons {
    display: flex;
    gap: 0.5rem;
    flex-wrap: wrap;
    margin-top: 0.5rem;
  }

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
  .model progress {
    width: 100%;
    margin-top: 6px;
  }
  .quiet {
    font-size: 0.86rem;
    margin: 0.2rem 0 0.4rem;
  }

  .url {
    width: 100%;
    font-size: 0.78rem;
    margin: 0.2rem 0;
  }

  .digest {
    font-size: 0.72rem;
    overflow-wrap: anywhere;
  }

  .advanced {
    margin-top: 0.6rem;
    font-size: 0.86rem;
  }

  .topn {
    display: flex;
    gap: 0.5rem;
    align-items: center;
    margin: 0.4rem 0 0.2rem;
  }

  .topn input {
    width: 4.5rem;
  }

  .topn input[aria-invalid='true'] {
    outline: 2px solid #b91c1c;
  }
</style>
