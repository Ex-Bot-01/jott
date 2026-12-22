<script lang="ts">
  // The left column: which folder this is, a way to make a note, a way to find one, the tree, and one line about the
  // index. Everything else the old toolbar offered lives in the row menu and the palette now.

  import Tree from './Tree.svelte'
  import Icon from './Icon.svelte'
  import type { Row, TreeSort } from './tree'
  import type { Status } from './statusLine'
  import type { ItemTone } from './statusItem'

  let {
    vaultName,
    vaultPath,
    recents,
    rows,
    open,
    selected,
    selectedFolder,
    destinationLabel,
    item,
    status,
    treeHost = $bindable(),
    ontoggle,
    onselect,
    onselectfolder,
    onmenu,
    onnewnote,
    onnewfolder,
    onsearch,
    onopenfolder,
    onrecent,
    onsettings,
    onabout,
    onstatus,
    onhide,
    todayActive = false,
    ontoday = null,
    sortOrder = 'name',
    onsortchange = null,
    onmoveinto,
    archivedCount = 0,
    showArchived = false,
    ontogglearchived = null,
    vaultMenu = $bindable(false),
  }: {
    vaultName: string | null
    vaultPath: string | null
    recents: string[]
    rows: Row[]
    open: Set<string>
    selected: string | null
    selectedFolder: string | null
    destinationLabel: string
    item: { text: string; tone: ItemTone }
    status: Status | null
    treeHost?: HTMLElement
    ontoggle: (rel: string) => void
    onselect: (rel: string) => void
    onselectfolder: (rel: string | null) => void
    onmenu: (rel: string | null, x: number, y: number) => void
    onnewnote: () => void
    onnewfolder: () => void
    onsearch: () => void
    onopenfolder: () => void
    onrecent: (path: string) => void
    onsettings: () => void
    onabout: () => void
    onstatus: () => void
    onhide: () => void
    todayActive?: boolean
    ontoday?: (() => void) | null
    sortOrder?: TreeSort
    onsortchange?: ((next: TreeSort) => void) | null
    onmoveinto?: (fromRel: string, destFolder: string) => void
    archivedCount?: number
    showArchived?: boolean
    ontogglearchived?: (() => void) | null
    /** Held by the window too, so Escape closes this menu before anything behind it. */
    vaultMenu?: boolean
  } = $props()

  function basename(path: string): string {
    const trimmed = path.replace(/[\\/]+$/, '')
    return trimmed.slice(Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\')) + 1) || trimmed
  }

  function choose(run: () => void) {
    vaultMenu = false
    run()
  }
</script>

<aside class="side">
  <header class="vault">
    <button
      type="button"
      class="vault-name flat"
      data-testid="vault-menu"
      title={vaultPath ?? 'Open a folder of notes'}
      aria-haspopup="menu"
      aria-expanded={vaultMenu}
      onclick={(event) => {
        event.stopPropagation()
        vaultMenu = !vaultMenu
      }}
    >
      <span class="label">{vaultName ?? 'No folder'}</span>
      <Icon name="chevron" size={12} />
    </button>
    <!-- Offered with no folder open too: the prompt then says what is missing and offers to choose one. -->
    <button type="button" class="icon" data-testid="toolbar-new-note" title="New note in {destinationLabel} (Ctrl+N)" onclick={onnewnote}>
      <Icon name="plus" />
    </button>
    <button type="button" class="icon" data-testid="toolbar-new-folder" title="New folder in {destinationLabel} (Ctrl+Shift+N)" onclick={onnewfolder}>
      <Icon name="folder-plus" />
    </button>
    {#if vaultName && onsortchange}
      <button
        type="button"
        class="icon"
        data-testid="sidebar-sort"
        title={sortOrder === 'name' ? 'Sorted by name — click to sort by last modified' : 'Sorted by last modified — click to sort by name'}
        aria-label="Toggle sort order"
        onclick={() => onsortchange(sortOrder === 'name' ? 'modified' : 'name')}
      >
        <Icon name="sort" size={14} />
      </button>
    {/if}
    <button type="button" class="icon" data-testid="hide-sidebar" title="Hide the sidebar (Ctrl+\)" aria-label="Hide the sidebar" onclick={onhide}>
      <Icon name="sidebar" />
    </button>
  </header>

  {#if vaultMenu}
    <div class="catch" role="presentation" onclick={() => (vaultMenu = false)}></div>
    <div class="vault-menu card" role="menu" data-testid="vault-menu-list">
      <button type="button" role="menuitem" class="flat" onclick={() => choose(onopenfolder)}>Open folder…</button>
      {#if recents.length > 0}
        <div class="sep">Recent</div>
        {#each recents as folder (folder)}
          <button type="button" role="menuitem" class="flat recent" data-testid="recent-folder" title={folder} onclick={() => choose(() => onrecent(folder))}>
            {basename(folder)}
          </button>
        {/each}
      {/if}
      <div class="rule"></div>
      {#if ontogglearchived && (archivedCount > 0 || showArchived)}
        <button
          type="button"
          role="menuitem"
          class="flat"
          data-testid="toggle-archived-originals"
          onclick={() => choose(ontogglearchived)}
        >
          {showArchived ? 'Hide archived originals' : `Show archived originals${archivedCount > 0 ? ` (${archivedCount})` : ''}`}
        </button>
        <div class="rule"></div>
      {/if}
      <button type="button" role="menuitem" class="flat" onclick={() => choose(onsettings)}>Settings <kbd>Ctrl ,</kbd></button>
      <button type="button" role="menuitem" class="flat" onclick={() => choose(onabout)}>About Jott</button>
    </div>
  {/if}

  {#if vaultName}
    <button type="button" class="find flat" data-testid="open-palette" onclick={onsearch}>
      <Icon name="search" size={14} />
      <span>Search or jump to…</span>
      <kbd>Ctrl P</kbd>
    </button>

    {#if ontoday}
      <button
        type="button"
        class="today-row flat"
        class:active={todayActive}
        data-testid="sidebar-today"
        title="Today’s tasks and daily note (Ctrl+Shift+T)"
        onclick={ontoday}
      >
        <Icon name="calendar" size={14} />
        <span>Today</span>
      </button>
    {/if}

    <div class="tree-host" bind:this={treeHost} tabindex="-1">
      <Tree {rows} {open} {selected} {ontoggle} {onselect} {selectedFolder} {onselectfolder} {onmenu} {onmoveinto} />
    </div>
  {:else}
    <div class="tree-host empty">
      <button type="button" class="primary" onclick={onopenfolder}>Open a folder</button>
    </div>
  {/if}

  <footer class="status" data-tone={item.tone}>
    <button type="button" class="item flat" data-testid="status-item" title={status?.text ?? item.text} onclick={onstatus}>
      <span class="dot" aria-hidden="true"></span>
      <span class="text">{item.text}</span>
    </button>
    <button type="button" class="icon" aria-label="Settings" title="Settings (Ctrl+,)" onclick={onsettings}>
      <Icon name="gear" />
    </button>
    {#if status?.progress}
      {#if status.progress.total !== null}
        <progress class="bar" value={status.progress.done} max={status.progress.total} aria-label={status.text}></progress>
      {:else}
        <div class="bar indeterminate" role="progressbar" aria-label={status.text}></div>
      {/if}
    {/if}
  </footer>
</aside>

<style>
  .side {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--side);
    border-right: 1px solid var(--line);
  }
  .vault {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 40px;
    padding: 0 8px 0 8px;
    flex: none;
  }
  .vault-name {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px 6px;
    font-weight: 600;
    border: 0;
    background: none;
    border-radius: 6px;
    text-align: start;
  }
  .vault-name:hover {
    background: var(--hover);
  }
  .vault-name .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .vault-name :global(svg) {
    color: var(--faint);
    flex: none;
  }
  .catch {
    position: fixed;
    inset: 0;
    z-index: 29;
  }
  .vault-menu {
    position: absolute;
    top: 38px;
    left: 8px;
    width: 230px;
    padding: 4px;
    display: grid;
    z-index: 30;
  }
  .vault-menu button {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 6px 10px;
    border: 0;
    border-radius: 6px;
    background: none;
    text-align: start;
  }
  .vault-menu button:hover {
    background: var(--hover);
  }
  .vault-menu .recent {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sep {
    padding: 6px 10px 2px;
    font-size: 11px;
    font-weight: 600;
    color: var(--faint);
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }
  .rule {
    height: 1px;
    background: var(--line);
    margin: 4px 6px;
  }
  .find {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 2px 10px 8px;
    height: 30px;
    padding: 0 8px 0 10px;
    border: 0;
    border-radius: 7px;
    color: var(--faint);
    background: var(--hover);
    flex: none;
  }
  .find:hover {
    background: var(--selected);
  }
  .today-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 6px 4px;
    padding: 5px 10px;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--muted);
    font-size: 13.5px;
    text-align: start;
    cursor: pointer;
  }
  .today-row:hover {
    background: var(--hover);
    color: var(--ink);
  }
  .today-row.active {
    background: var(--selected);
    color: var(--ink);
    font-weight: 500;
  }
  .find kbd {
    margin-inline-start: auto;
  }
  .tree-host {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    outline: none;
  }
  .tree-host.empty {
    display: grid;
    place-items: start center;
    padding-top: 24px;
  }
  .status {
    position: relative;
    display: flex;
    align-items: center;
    gap: 4px;
    height: 36px;
    padding: 0 8px;
    border-top: 1px solid var(--line);
    flex: none;
  }
  .item {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 3px 8px;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--muted);
    font-size: 12px;
    text-align: start;
  }
  .item:hover {
    background: var(--hover);
  }
  .text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: none;
    background: var(--faint);
  }
  [data-tone='ok'] .dot {
    background: #2f9e44;
  }
  [data-tone='busy'] .dot {
    background: var(--accent);
    animation: pulse 1.2s ease-in-out infinite;
  }
  [data-tone='warn'] .dot {
    background: #d9832b;
  }
  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
  .bar {
    position: absolute;
    left: 0;
    right: 0;
    top: -1px;
    width: 100%;
    height: 2px;
    border: 0;
    appearance: none;
    background: transparent;
    accent-color: var(--accent);
  }
  .bar::-webkit-progress-bar {
    background: transparent;
  }
  .bar::-webkit-progress-value {
    background: var(--accent);
  }
  .indeterminate {
    background: repeating-linear-gradient(90deg, var(--accent) 0 25%, transparent 25% 50%) 0 0 / 200% 100%;
    animation: slide 1.4s linear infinite;
  }
  @keyframes slide {
    to {
      background-position: -200% 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .indeterminate,
    [data-tone='busy'] .dot {
      animation: none;
    }
  }
</style>
