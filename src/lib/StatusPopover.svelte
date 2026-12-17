<script lang="ts">
  // What the index is doing, in full: np's last sentence, the model, how search matches, what the tree's dots mean,
  // and the two things a person can do about it. It opens from the status item at the foot of the sidebar. It stays
  // mounted while closed (`hidden`), so a late answer from np updates it without a redraw when it opens.

  import { DOT_LABEL, dotState, dotTitle, type ModelFacts } from './modelStatus'
  import { MODE_WORD, type SearchMode } from './searchSettings'
  import { MARKER_LEGEND } from './tree'
  import type { Status } from './statusLine'
  import type { Need } from './statusItem'

  let {
    open,
    status,
    mode,
    model,
    awaitingIndex,
    awaitingEmbed,
    formatsNotice,
    npMissing,
    vaultOpen,
    need = null,
    onneed = () => {},
    imageSummary = null,
    unresolvedCount = 0,
    onindex,
    onsettings,
    onclose,
  }: {
    open: boolean
    status: Status | null
    mode: SearchMode | null
    model: ModelFacts | null
    awaitingIndex: number
    awaitingEmbed: number
    formatsNotice: string | null
    npMissing: { message: string; installHint: string } | null
    vaultOpen: boolean
    /** What the folder needs from the person before it is searched by meaning, with the button that does it. */
    need?: Need | null
    onneed?: (action: Need['action']) => void
    /** Summary of how the last embedding pass handled linked images (embedded vs skipped cleanly). */
    imageSummary?: string | null
    unresolvedCount?: number
    onindex: () => void
    onsettings: () => void
    onclose: () => void
  } = $props()
</script>

{#if open}
  <div class="catch" role="presentation" onclick={onclose}></div>
{/if}
<div class="pop card" role="dialog" aria-label="Index and search" data-testid="status-popover" hidden={!open}>
  <h3>Index and search</h3>

  {#if npMissing}
    <p class="warn">{npMissing.message} <span class="hint">{npMissing.installHint}</span></p>
  {/if}

  {#if need && vaultOpen}
    <div class="need" data-testid="status-need">
      <p class="warn">{need.sentence}</p>
      <button type="button" class="primary" data-testid="status-need-action" onclick={() => onneed(need.action)}>{need.button}</button>
    </div>
  {/if}

  <dl>
    <dt>Last pass</dt>
    <dd class="text" data-tone={status?.tone ?? 'neutral'}>{status ? status.text : 'idle'}</dd>
    {#if vaultOpen}
      <dt>Not indexed yet</dt>
      <dd>{awaitingIndex === 1 ? '1 note' : `${awaitingIndex} notes`}</dd>
      <dt>Not searchable by meaning</dt>
      <dd>{awaitingEmbed === 1 ? '1 note' : `${awaitingEmbed} notes`}</dd>
      {#if unresolvedCount > 0}
        <dt>Unresolved links</dt>
        <dd>{unresolvedCount === 1 ? '1 link' : `${unresolvedCount} links`}</dd>
      {/if}
    {/if}
    {#if mode !== null}
      <dt>Search matches</dt>
      <dd><span data-testid="search-mode" title="How search matches what you type. Settings changes it.">{MODE_WORD[mode]}</span></dd>
    {/if}
    {#if model !== null}
      {@const state = dotState(model)}
      <dt>Model</dt>
      <dd>
        <button type="button" class="model-dot" data-testid="model-dot" data-state={state} title={dotTitle(model)} aria-label={dotTitle(model)} onclick={onsettings}>
          <span class="bead" aria-hidden="true"></span>
          <span class="word">{DOT_LABEL[state]}</span>
        </button>
      </dd>
    {/if}
  </dl>

  {#if vaultOpen}
    <div class="legend" data-testid="marker-legend">
      {#each MARKER_LEGEND as entry (entry.tone)}
        <span class="key"
          ><span class="marker" data-tone={entry.tone} aria-hidden="true"><span class="disc"></span><span class="glyph">{entry.marker}</span></span
          >{entry.word}</span
        >
      {/each}
    </div>
  {/if}
  {#if imageSummary}
    <p class="quiet formats" data-testid="image-embed-summary">{imageSummary}</p>
  {/if}
  {#if formatsNotice}
    <p class="quiet formats" data-testid="formats-notice">{formatsNotice}</p>
  {/if}

  <div class="buttons">
    {#if vaultOpen}
      <button type="button" title="Index and embed whatever is waiting, now" onclick={onindex}>Index now</button>
    {/if}
    <button type="button" onclick={onsettings}>Search settings…</button>
  </div>
</div>

<style>
  .catch {
    position: fixed;
    inset: 0;
    z-index: 29;
  }
  .pop {
    position: fixed;
    left: 10px;
    bottom: 44px;
    width: 320px;
    max-width: calc(100vw - 20px);
    padding: 12px 14px;
    font-size: 12.5px;
    z-index: 30;
  }
  .pop[hidden] {
    display: none;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 13px;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 12px;
    margin: 0;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    text-align: end;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .text[data-tone='warn'] {
    color: #b8863b;
  }
  .model-dot {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: 0;
    background: none;
    padding: 0;
    font-weight: 500;
  }
  .bead {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: color-mix(in srgb, currentColor 35%, transparent);
  }
  .model-dot[data-state='active'] .bead {
    background: #2f9e44;
  }
  .model-dot[data-state='ready'] .bead {
    background: #0c8599;
  }
  .model-dot[data-state='waiting'] .bead {
    background: #d9832b;
  }
  .model-dot[data-state='other'] .bead {
    background: #4263eb;
  }
  .model-dot[data-state='server'] .bead {
    background: #2f9e44;
    box-shadow: 0 0 0 2px color-mix(in srgb, #2f9e44 25%, transparent);
  }
  .model-dot[data-state='unknown'] .bead {
    background: transparent;
    box-shadow: inset 0 0 0 1.5px color-mix(in srgb, currentColor 60%, transparent);
  }
  .legend {
    display: grid;
    gap: 3px;
    margin-top: 10px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
    color: var(--muted);
    font-size: 11.5px;
  }
  .key {
    display: inline-flex;
    gap: 6px;
    align-items: center;
  }
  /* The same drawing as the tree's markers, so the key shows what the rows show. */
  .marker {
    width: 0.9rem;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-weight: 700;
  }
  .marker .disc {
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 50%;
  }
  .marker .glyph {
    display: none;
  }
  .marker[data-tone='embedded'] .disc {
    background: #2f9e44;
  }
  .marker[data-tone='queued'] .disc {
    background: color-mix(in srgb, #0c8599 45%, transparent);
    box-shadow: inset 0 0 0 1.5px #0c8599;
  }
  .marker[data-tone='waiting'] .disc {
    box-shadow: inset 0 0 0 1.5px color-mix(in srgb, currentColor 55%, transparent);
  }
  .marker[data-tone='refused'] .disc {
    display: none;
  }
  .marker[data-tone='refused'] .glyph {
    display: inline;
    color: #b8863b;
  }
  @media (forced-colors: active) {
    .marker .disc {
      display: none;
    }
    .marker .glyph {
      display: inline;
    }
  }
  .need {
    display: grid;
    gap: 6px;
    justify-items: start;
    margin: 0 0 10px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }
  .need .warn {
    margin: 0;
  }
  .formats {
    margin: 8px 0 0;
    color: var(--muted);
    font-size: 11.5px;
  }
  .warn {
    margin: 0 0 8px;
    color: #b8863b;
  }
  .hint {
    display: block;
    color: var(--muted);
  }
  .buttons {
    display: flex;
    gap: 8px;
    margin-top: 12px;
  }
  @media (prefers-color-scheme: dark) {
    .text[data-tone='warn'],
    .warn {
      color: #d9a441;
    }
  }
</style>
