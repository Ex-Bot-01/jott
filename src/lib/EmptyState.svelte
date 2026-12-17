<script lang="ts">
  // The pane with no note on it. With a folder open: the notes opened last, and the three keys worth knowing. Without
  // one: the one thing to do.

  import { displayName, folderOf } from './palette'

  let {
    vaultOpen,
    recent,
    npMissing,
    onopen,
    onopenfolder,
    ontoday = null,
  }: {
    vaultOpen: boolean
    recent: { rel: string; when: string }[]
    npMissing: { message: string; installHint: string } | null
    onopen: (rel: string) => void
    onopenfolder: () => void
    ontoday?: (() => void) | null
  } = $props()
</script>

{#if vaultOpen}
  <div class="empty" data-testid="empty-state">
    {#if ontoday}
      <div class="today-cta">
        <button type="button" class="today-btn" data-testid="empty-open-today" onclick={ontoday}>
          <span>Today’s tasks &amp; daily note</span>
          <kbd>Ctrl Shift T</kbd>
        </button>
      </div>
    {/if}
    {#if recent.length > 0}
      <h2>Recent</h2>
      <ul data-testid="recent-notes">
        {#each recent as entry (entry.rel)}
          <li>
            <button type="button" class="flat r" title={entry.rel} onclick={() => onopen(entry.rel)}>
              <span>{#if folderOf(entry.rel)}<span class="folder">{folderOf(entry.rel)} / </span>{/if}{displayName(entry.rel)}</span>
              <small>{entry.when}</small>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="lead">Nothing open.</p>
      <p class="quiet">Pick a note on the left, or make a new one.</p>
    {/if}
    <div class="keys">
      <span><kbd>Ctrl P</kbd> search</span>
      <span><kbd>Ctrl N</kbd> new note</span>
      <span><kbd>Ctrl \</kbd> sidebar</span>
    </div>
  </div>
{:else}
  <div class="empty" data-testid="no-note">
    <p class="lead">Open a folder of notes</p>
    <p class="quiet">Jott reads and writes plain markdown files wherever you keep them.</p>
    {#if npMissing}
      <p class="warn">{npMissing.message} <span class="quiet">{npMissing.installHint}</span></p>
    {/if}
    <p><button type="button" class="primary" onclick={onopenfolder}>Open a folder</button></p>
  </div>
{/if}

<style>
  .empty {
    width: min(520px, calc(100% - 48px));
    margin: 12vh auto 0;
  }
  h2 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--faint);
    font-weight: 600;
    margin: 0 0 8px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .r {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    width: calc(100% + 20px);
    margin: 0 -10px;
    padding: 7px 10px;
    border: 0;
    border-radius: 7px;
    background: none;
    text-align: start;
  }
  .r:hover {
    background: var(--hover);
  }
  .r span {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .folder,
  small,
  .quiet {
    color: var(--faint);
  }
  small {
    flex: none;
  }
  .lead {
    font-size: 17px;
    font-weight: 600;
    margin: 0 0 4px;
  }
  p {
    margin: 0 0 8px;
  }
  .warn {
    color: #b8863b;
  }
  .keys {
    display: flex;
    flex-wrap: wrap;
    gap: 18px;
    margin-top: 34px;
    color: var(--muted);
  }
  .keys span {
    display: inline-flex;
    gap: 6px;
    align-items: center;
  }
  .today-cta {
    margin: 0 0 22px;
  }
  .today-btn {
    width: 100%;
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 9px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--side);
    color: var(--ink);
    font-weight: 500;
    cursor: pointer;
  }
  .today-btn:hover {
    background: var(--hover);
    border-color: var(--line-strong);
  }
</style>
