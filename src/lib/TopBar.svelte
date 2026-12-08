<script lang="ts">
  // The line above the note: where it lives, whether it is saved, and a menu of what can be done to it. With no note
  // open it holds only the button that brings the sidebar back, when the sidebar is hidden.

  import Icon from './Icon.svelte'
  import { displayName, folderOf } from './palette'
  import type { MarkerTone } from './tree'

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
    menuOpen = $bindable(false),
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
    /** Convert the open note to the Open Knowledge Format. Absent where the note cannot be changed. */
    onokf?: (() => void) | null
    /** Held by the window too, so Escape closes this menu before anything behind it. */
    menuOpen?: boolean
  } = $props()

  function choose(run: () => void) {
    menuOpen = false
    run()
  }
</script>

<div class="top" data-testid="top-bar">
  {#if sidebarHidden}
    <button type="button" class="icon" data-testid="show-sidebar" title="Show the sidebar (Ctrl+\)" aria-label="Show the sidebar" onclick={onshowsidebar}>
      <Icon name="sidebar" />
    </button>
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
    {#if onokf && !readonly}
      <button
        type="button"
        class="okf"
        data-testid="convert-okf"
        title="Convert this note to the Open Knowledge Format with the chat model. You see the result before anything changes."
        onclick={onokf}
      >
        <Icon name="convert" />
        <span>OKF</span>
      </button>
    {/if}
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
        menuOpen = !menuOpen
      }}
    >
      <Icon name="more" />
    </button>
    {#if menuOpen}
      <div class="catch" role="presentation" onclick={() => (menuOpen = false)}></div>
      <div class="menu card" role="menu">
        {#if versionsOn && !readonly}
          <button type="button" role="menuitem" class="flat" data-testid="editor-versions" onclick={() => choose(onversions)}>Earlier versions…</button>
        {/if}
        {#if !readonly}
          <button type="button" role="menuitem" class="flat" data-testid="editor-rename" onclick={() => choose(onrename)}>Rename… <kbd>F2</kbd></button>
          <button type="button" role="menuitem" class="flat" data-testid="editor-move" onclick={() => choose(onmove)}>Move to…</button>
          <button type="button" role="menuitem" class="flat" data-testid="editor-trash" onclick={() => choose(ontrash)}>Move to trash <kbd>Del</kbd></button>
          <div class="rule"></div>
        {/if}
        <button type="button" role="menuitem" class="flat" data-testid="editor-close" title="Close this note (Escape)" onclick={() => choose(onclose)}>Close <kbd>Ctrl W</kbd></button>
      </div>
    {/if}
  {:else}
    <span class="grow"></span>
    {@render chatButton()}
  {/if}
</div>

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
  @media (prefers-color-scheme: dark) {
    .phase[data-phase='dirty'],
    .phase[data-phase='conflict'] {
      color: #d9a441;
    }
  }
</style>
