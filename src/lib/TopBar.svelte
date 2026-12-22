<script lang="ts">
  // The line above the note: where it lives, whether it is saved, and a menu of what can be done to it. With no note
  // open it holds only the button that brings the sidebar back, when the sidebar is hidden.

  import Icon from './Icon.svelte'
  import { displayName, folderOf } from './palette'
  import type { MarkerTone } from './tree'
  import { MODE_LABEL, MODE_TITLE, VIEW_MODES, type ViewMode } from './editorMode'
  import type { OutlineHeading } from './navHistory'

  let {
    rel,
    readonly,
    saveWord,
    savePhase,
    versionsOn,
    sidebarHidden,
    onshowsidebar,
    onversions,
    onrename,
    onmove,
    ontrash,
    onclose,
    chatOpen = false,
    onchat = () => {},
    stamp = null,
    onokf = null,
    onmakeokf = null,
    onokfcluster = null,
    onokfimport = null,
    onokfbundle = null,
    mode = null,
    onmode = () => {},
    canBack = false,
    canForward = false,
    onback = () => {},
    onforward = () => {},
    headings = [],
    onjumpheading = () => {},
    pinnedActive = false,
    onpin = null,
    onfind = null,
    onreveal = null,
    menuOpen = $bindable(false),
    okfOpen = $bindable(false),
    outlineOpen = $bindable(false),
  }: {
    rel: string | null
    readonly: boolean
    saveWord: string
    savePhase: string
    versionsOn: boolean
    sidebarHidden: boolean
    onshowsidebar: () => void
    onversions: () => void
    onrename: () => void
    onmove: () => void
    ontrash: () => void
    onclose: () => void
    chatOpen?: boolean
    onchat?: () => void
    /** Whether the open note is embedded, in the tree's own words and tone. */
    stamp?: { tone: MarkerTone; title: string } | null
    /** Restructure the open note as an OKF concept with the chat model. Absent where the note cannot be changed. */
    onokf?: (() => void) | null
    /** Add or edit the open note's OKF fields, without a model. Absent where the note cannot be changed. */
    onmakeokf?: (() => void) | null
    /** Cluster loose vault notes into subfolders of an OKF bundle and archive the raw originals. */
    onokfcluster?: (() => void) | null
    /** Turn documents into OKF concepts in a bundle. */
    onokfimport?: (() => void) | null
    /** Create or check an OKF bundle in this folder. */
    onokfbundle?: (() => void) | null
    /** How the open note is shown; `null` hides the switcher. */
    mode?: ViewMode | null
    onmode?: (mode: ViewMode) => void
    canBack?: boolean
    canForward?: boolean
    onback?: () => void
    onforward?: () => void
    headings?: OutlineHeading[]
    onjumpheading?: (line: number) => void
    pinnedActive?: boolean
    onpin?: (() => void) | null
    onfind?: (() => void) | null
    onreveal?: (() => void) | null
    /** Held by the window too, so Escape closes this menu before anything behind it. */
    menuOpen?: boolean
    /** The OKF button's menu; held by the window for the same reason. */
    okfOpen?: boolean
    outlineOpen?: boolean
  } = $props()

  function choose(run: () => void) {
    menuOpen = false
    okfOpen = false
    outlineOpen = false
    run()
  }

  const hasOkf = $derived(
    onmakeokf !== null || onokf !== null || onokfcluster !== null || onokfimport !== null || onokfbundle !== null,
  )
</script>

<div class="top" data-testid="top-bar">
  {#if sidebarHidden}
    <button type="button" class="icon" data-testid="show-sidebar" title="Show the sidebar (Ctrl+\)" aria-label="Show the sidebar" onclick={onshowsidebar}>
      <Icon name="sidebar" />
    </button>
  {/if}
  {#if canBack || canForward}
    <div class="nav-arrows">
      <button type="button" class="icon" data-testid="nav-back" disabled={!canBack} title="Back (Alt+Left)" aria-label="Back" onclick={onback}>
        <Icon name="arrow-left" size={14} />
      </button>
      <button type="button" class="icon" data-testid="nav-forward" disabled={!canForward} title="Forward (Alt+Right)" aria-label="Forward" onclick={onforward}>
        <Icon name="arrow-right" size={14} />
      </button>
    </div>
  {/if}
  {#if rel !== null}
    <span class="note-name" data-testid="note-name" title={rel}>
      {#if folderOf(rel)}<span class="folder">{folderOf(rel).split('/').join(' / ')}</span><span class="slash">/</span>{/if}<b>{readonly ? rel.slice(rel.lastIndexOf('/') + 1) : displayName(rel)}</b>
    </span>
    {#if readonly}
      <span class="word">read-only</span>
    {:else if saveWord}
      <span class="word phase" data-phase={savePhase} data-testid="save-word">{saveWord}</span>
    {/if}
    {#if stamp && stamp.tone !== 'none'}
      <span class="stamp" data-tone={stamp.tone} data-testid="note-stamp" title={stamp.title}>
        <span class="bead" aria-hidden="true"></span>{stamp.tone === 'embedded' ? 'embedded' : stamp.tone === 'queued' ? 'not embedded' : stamp.tone === 'waiting' ? 'not indexed' : 'refused'}
      </span>
    {/if}
    <span class="grow"></span>
    {#if mode}
      <div class="modes" role="radiogroup" aria-label="How the note is shown" data-testid="view-modes">
        {#each VIEW_MODES as each (each)}
          <button
            type="button"
            role="radio"
            data-view={each}
            aria-checked={mode === each}
            title={MODE_TITLE[each]}
            onclick={() => onmode(each)}>{MODE_LABEL[each]}</button>
        {/each}
      </div>
    {/if}
    {#if headings.length > 0}
      <button
        type="button"
        class="icon"
        class:on={outlineOpen}
        data-testid="toggle-outline"
        title="Outline ({headings.length} headings)"
        aria-label="Outline"
        aria-haspopup="menu"
        aria-expanded={outlineOpen}
        onclick={(event) => {
          event.stopPropagation()
          menuOpen = false
          okfOpen = false
          outlineOpen = !outlineOpen
        }}
      >
        <Icon name="list" size={15} />
      </button>
      {#if outlineOpen}
        <div class="catch" role="presentation" onclick={() => (outlineOpen = false)}></div>
        <div class="menu card outline-menu" role="menu" data-testid="outline-menu">
          {#each headings as h (`${h.line}:${h.text}`)}
            <button
              type="button"
              role="menuitem"
              class="flat outline-item"
              style:padding-inline-start={`${8 + (h.level - 1) * 12}px`}
              onclick={() => choose(() => onjumpheading(h.line))}
            >
              <span>{h.text}</span>
              <small>:{h.line}</small>
            </button>
          {/each}
        </div>
      {/if}
    {/if}
    {#if onpin}
      <button
        type="button"
        class="icon"
        class:on={pinnedActive}
        data-testid="pin-note"
        title={pinnedActive ? 'Unpin reference note' : 'Pin this note beside the editor'}
        aria-label="Pin beside editor"
        onclick={onpin}
      >
        <Icon name="pin" size={15} />
      </button>
    {/if}
    {@render okfButton()}
    {@render chatButton()}
    <button
      type="button"
      class="icon"
      data-testid="note-menu"
      title="Note actions"
      aria-label="Note actions"
      aria-haspopup="menu"
      aria-expanded={menuOpen}
      onclick={(event) => {
        event.stopPropagation()
        okfOpen = false
        outlineOpen = false
        menuOpen = !menuOpen
      }}
    >
      <Icon name="more" />
    </button>
    {#if menuOpen}
      <div class="catch" role="presentation" onclick={() => (menuOpen = false)}></div>
      <div class="menu card" role="menu">
        {#if onfind}
          <button type="button" role="menuitem" class="flat" data-testid="editor-find" onclick={() => choose(onfind)}>Find in note… <kbd>Ctrl F</kbd></button>
        {/if}
        {#if onreveal}
          <button type="button" role="menuitem" class="flat" data-testid="editor-reveal" onclick={() => choose(onreveal)}>Show in folder</button>
        {/if}
        {#if onfind || onreveal}
          <div class="rule"></div>
        {/if}
        {#if versionsOn && !readonly}
          <button type="button" role="menuitem" class="flat" data-testid="editor-versions" onclick={() => choose(onversions)}>Earlier versions…</button>
        {/if}
        {#if !readonly}
          <button type="button" role="menuitem" class="flat" data-testid="editor-rename" onclick={() => choose(onrename)}>Rename… <kbd>F2</kbd></button>
          <button type="button" role="menuitem" class="flat" data-testid="editor-move" onclick={() => choose(onmove)}>Move to…</button>
          <button type="button" role="menuitem" class="flat" data-testid="editor-trash" onclick={() => choose(ontrash)}>Move to trash <kbd>Del</kbd></button>
          <div class="rule"></div>
        {/if}
        <button type="button" role="menuitem" class="flat" data-testid="editor-close" title="Close this note (Ctrl+W)" onclick={() => choose(onclose)}>Close <kbd>Ctrl W</kbd></button>
      </div>
    {/if}
  {:else}
    <span class="grow"></span>
    {@render okfButton()}
    {@render chatButton()}
  {/if}
</div>

{#snippet okfButton()}
  {#if hasOkf}
    <button
      type="button"
      class="okf"
      data-testid="convert-okf"
      title="Open Knowledge Format: give this note OKF fields, restructure it, import documents, or check a bundle"
      aria-haspopup="menu"
      aria-expanded={okfOpen}
      onclick={(event) => {
        event.stopPropagation()
        menuOpen = false
        okfOpen = !okfOpen
      }}
    >
      <Icon name="convert" />
      <span>OKF</span>
    </button>
  {/if}
  {#if okfOpen}
    <div class="catch" role="presentation" onclick={() => (okfOpen = false)}></div>
    <div class="menu card okf-menu" role="menu" data-testid="okf-menu">
      {#if onmakeokf}
        <button type="button" role="menuitem" class="flat" data-testid="okf-menu-fields" onclick={() => choose(onmakeokf)}>
          <span>OKF fields…<small>Type, title, description, tags, generated and verified at the top. The text is not changed.</small></span>
        </button>
      {/if}
      {#if onokf}
        <button type="button" role="menuitem" class="flat" data-testid="okf-menu-restructure" onclick={() => choose(onokf)}>
          <span>Restructure with AI…<small>The chat model rewrites the note as a concept; you review it first.</small></span>
        </button>
      {/if}
      {#if (onmakeokf || onokf) && (onokfcluster || onokfimport || onokfbundle)}<div class="rule"></div>{/if}
      {#if onokfcluster}
        <button type="button" role="menuitem" class="flat" data-testid="okf-menu-cluster" onclick={() => choose(onokfcluster)}>
          <span>Cluster notes into bundle…<small>Group loose notes into OKF subfolders and archive the originals.</small></span>
        </button>
      {/if}
      {#if onokfimport}
        <button type="button" role="menuitem" class="flat" data-testid="okf-menu-import" onclick={() => choose(onokfimport)}>
          <span>Import as OKF…<small>Turn documents, web pages or notes into concepts in a bundle.</small></span>
        </button>
      {/if}
      {#if onokfbundle}
        <button type="button" role="menuitem" class="flat" data-testid="okf-menu-bundle" onclick={() => choose(onokfbundle)}>
          <span>OKF bundle…<small>Create a bundle, check it, refresh its indexes.</small></span>
        </button>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet chatButton()}
  <button
    type="button"
    class="icon"
    class:on={chatOpen}
    data-testid="toggle-chat"
    title={chatOpen ? 'Close the chat (Ctrl+L)' : 'Ask your notes (Ctrl+L)'}
    aria-label={chatOpen ? 'Close the chat' : 'Ask your notes'}
    aria-pressed={chatOpen}
    onclick={onchat}
  >
    <Icon name="chat" />
  </button>
{/snippet}

<style>
  .top {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 40px;
    padding: 0 10px 0 14px;
    flex: none;
    min-width: 0;
  }
  .note-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--faint);
  }
  .note-name b {
    color: var(--ink);
    font-weight: 500;
  }
  .slash {
    margin: 0 6px;
  }
  .word {
    color: var(--faint);
    font-size: 12px;
    white-space: nowrap;
  }
  .phase[data-phase='dirty'],
  .phase[data-phase='conflict'] {
    color: #b8863b;
  }
  .grow {
    flex: 1;
  }
  .stamp {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--faint);
    font-size: 12px;
    white-space: nowrap;
  }
  .stamp .bead {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px color-mix(in srgb, currentColor 55%, transparent);
  }
  .stamp[data-tone='embedded'] .bead {
    background: #2f9e44;
    box-shadow: none;
  }
  .stamp[data-tone='queued'] .bead {
    background: color-mix(in srgb, #0c8599 45%, transparent);
    box-shadow: inset 0 0 0 1.5px #0c8599;
  }
  .stamp[data-tone='refused'] .bead {
    background: #d9832b;
    box-shadow: none;
  }
  .okf {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 9px;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
  }
  .icon.on {
    color: var(--accent);
  }
  .modes {
    display: inline-flex;
    padding: 2px;
    gap: 1px;
    border-radius: 7px;
    background: var(--hover);
    flex-shrink: 0;
  }
  .modes button {
    height: 1.45rem;
    padding: 0 0.42rem;
    border: 0;
    border-radius: 5px;
    background: none;
    color: var(--muted);
    font-size: 11.5px;
    white-space: nowrap;
  }
  .nav-arrows {
    display: inline-flex;
    align-items: center;
    gap: 1px;
    flex: none;
  }
  .nav-arrows button:disabled {
    opacity: 0.35;
  }
  .outline-menu {
    width: 260px;
    max-height: 320px;
    overflow-y: auto;
  }
  .outline-item span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .outline-item small {
    color: var(--faint);
    font-size: 11px;
  }
  @media (max-width: 860px) {
    .stamp {
      display: none;
    }
    .modes button {
      padding: 0 0.32rem;
      font-size: 11px;
    }
  }
  .modes button:hover {
    color: var(--ink);
  }
  .modes button[aria-checked='true'] {
    background: var(--paper);
    color: var(--ink);
    box-shadow: 0 1px 2px rgb(0 0 0 / 12%);
  }
  .catch {
    position: fixed;
    inset: 0;
    z-index: 29;
  }
  .menu {
    position: absolute;
    top: 36px;
    right: 10px;
    min-width: 210px;
    padding: 4px;
    display: grid;
    z-index: 30;
  }
  .menu button {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    padding: 6px 10px;
    border: 0;
    border-radius: 6px;
    background: none;
    text-align: start;
  }
  .menu button:hover {
    background: var(--hover);
  }
  .rule {
    height: 1px;
    background: var(--line);
    margin: 4px 6px;
  }
  .okf-menu {
    width: 21rem;
  }
  .okf-menu span {
    display: grid;
    gap: 1px;
  }
  .okf-menu small {
    color: var(--faint);
    font-size: 11.5px;
    white-space: normal;
  }
  @media (prefers-color-scheme: dark) {
    .phase[data-phase='dirty'],
    .phase[data-phase='conflict'] {
      color: #d9a441;
    }
  }
</style>
