<script lang="ts">
  // Quiet, collapsible Links & Backlinks footer for the open note, powered by np's `links.list` (with local fallback).

  import Icon from './Icon.svelte'
  import { displayName, folderOf } from './palette'
  import type { NoteLinksView } from './ipc'

  let {
    links,
    onopen,
    onjump,
  }: {
    links: NoteLinksView | null
    onopen: (rel: string, highlight?: string) => void
    onjump?: (line: number) => void
  } = $props()

  let expanded = $state(false)

  const incoming = $derived(links?.incoming ?? [])
  const brokenHere = $derived((links?.outgoing ?? []).filter((o) => o.dst === null))
  const resolvedOut = $derived((links?.outgoing ?? []).filter((o) => o.dst !== null))
  const totalSummary = $derived(incoming.length + brokenHere.length)
</script>

{#if links && (incoming.length > 0 || brokenHere.length > 0 || resolvedOut.length > 0)}
  <footer class="backlinks" class:open={expanded} data-testid="backlinks-panel">
    <button
      type="button"
      class="summary flat"
      data-testid="backlinks-toggle"
      aria-expanded={expanded}
      onclick={() => (expanded = !expanded)}
    >
      <Icon name="link" size={13} />
      <span>
        {#if incoming.length > 0}
          <b>{incoming.length}</b> {incoming.length === 1 ? 'backlink' : 'backlinks'}
        {:else}
          0 backlinks
        {/if}
        {#if resolvedOut.length > 0}
          <span class="sep">·</span> {resolvedOut.length} outgoing
        {/if}
        {#if brokenHere.length > 0}
          <span class="sep">·</span> <span class="warn">{brokenHere.length} unresolved</span>
        {/if}
      </span>
      <span class="chev" aria-hidden="true">{expanded ? '▾' : '▸'}</span>
    </button>

    {#if expanded}
      <div class="body">
        {#if incoming.length > 0}
          <div class="group">
            <h4>Linked from ({incoming.length})</h4>
            <ul>
              {#each incoming as edge (`${edge.src}:${edge.line}:${edge.target}`)}
                <li>
                  <button
                    type="button"
                    class="flat hit"
                    data-testid="backlink-item"
                    onclick={() => onopen(edge.src, edge.target)}
                  >
                    <span class="title">
                      {#if folderOf(edge.src)}<span class="folder">{folderOf(edge.src)} / </span>{/if}<b>{displayName(edge.src)}</b>
                      <small>line {edge.line}</small>
                    </span>
                    {#if edge.snippet}
                      <span class="snippet">{edge.snippet}</span>
                    {/if}
                  </button>
                </li>
              {/each}
            </ul>
          </div>
        {/if}

        {#if brokenHere.length > 0}
          <div class="group">
            <h4 class="warn">Unresolved in this note ({brokenHere.length})</h4>
            <ul>
              {#each brokenHere as dead (`${dead.line}:${dead.target}`)}
                <li>
                  <button
                    type="button"
                    class="flat hit"
                    data-testid="unresolved-link-item"
                    onclick={() => onjump?.(dead.line)}
                  >
                    <span class="title">
                      <code>{dead.target}</code>
                      <small>line {dead.line} — target missing or ambiguous</small>
                    </span>
                  </button>
                </li>
              {/each}
            </ul>
          </div>
        {/if}

        {#if resolvedOut.length > 0 && totalSummary === 0}
          <div class="group">
            <h4>Links from this note ({resolvedOut.length})</h4>
            <ul>
              {#each resolvedOut as out (`${out.line}:${out.dst}`)}
                <li>
                  <button type="button" class="flat hit" onclick={() => out.dst && onopen(out.dst)}>
                    <span class="title">
                      <b>{displayName(out.dst ?? out.target)}</b>
                      <small>line {out.line}</small>
                    </span>
                  </button>
                </li>
              {/each}
            </ul>
          </div>
        {/if}
      </div>
    {/if}
  </footer>
{/if}

<style>
  .backlinks {
    flex: none;
    border-top: 1px solid var(--line);
    background: var(--paper);
    font-size: 12.5px;
  }
  .summary {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 6px 16px;
    border: 0;
    background: none;
    color: var(--muted);
    text-align: start;
    cursor: pointer;
  }
  .summary:hover {
    background: var(--hover);
    color: var(--ink);
  }
  .summary b {
    color: var(--ink);
    font-weight: 600;
  }
  .sep {
    margin: 0 3px;
    color: var(--faint);
  }
  .warn {
    color: #b8863b;
  }
  .chev {
    margin-inline-start: auto;
    color: var(--faint);
    font-size: 11px;
  }
  .body {
    max-height: 210px;
    overflow-y: auto;
    padding: 4px 16px 12px;
    display: grid;
    gap: 10px;
  }
  h4 {
    margin: 2px 0 4px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--faint);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 2px;
  }
  .hit {
    width: 100%;
    display: grid;
    gap: 2px;
    padding: 5px 8px;
    border: 0;
    border-radius: 6px;
    background: none;
    text-align: start;
    cursor: pointer;
  }
  .hit:hover {
    background: var(--hover);
  }
  .title {
    display: flex;
    align-items: baseline;
    gap: 6px;
    color: var(--ink);
  }
  .folder,
  small {
    color: var(--faint);
    font-size: 11.5px;
  }
  .snippet {
    color: var(--muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  @media (prefers-color-scheme: dark) {
    .warn {
      color: #d9a441;
    }
  }
</style>
