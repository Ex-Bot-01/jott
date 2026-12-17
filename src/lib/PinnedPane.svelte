<script lang="ts">
  // Side-by-side reference pane: holds one pinned note (rendered read-only) or a vault image viewer beside the editor.

  import Icon from './Icon.svelte'
  import Preview from './Preview.svelte'
  import { displayName, folderOf } from './palette'
  import { loadVaultImageUrl } from './vaultImages'
  import * as ipc from './ipc'
  import { linkGoal, wikilinkGoal, type LinkGoal } from './noteLinks'
  import type { NodeEntry } from './ipc'

  let {
    rel,
    kind,
    linkedNotes = [],
    nodes = [],
    canInsert = false,
    onopen,
    onopenlink,
    oninsertimage,
    onreveal,
    onclose,
  }: {
    rel: string
    kind: 'Note' | 'Image'
    linkedNotes?: string[]
    nodes?: NodeEntry[]
    canInsert?: boolean
    onopen: (rel: string) => void
    onopenlink: (goal: Exclude<LinkGoal, { kind: 'none' } | { kind: 'anchor' }>) => void
    oninsertimage?: (imageRel: string) => void
    onreveal?: (rel: string) => void
    onclose: () => void
  } = $props()

  let html = $state('')
  let imageUrl = $state<string | null>(null)
  let loading = $state(true)
  let error = $state<string | null>(null)

  $effect(() => {
    const target = rel
    const targetKind = kind
    loading = true
    error = null
    html = ''
    imageUrl = null
    let cancelled = false

    void (async () => {
      try {
        if (targetKind === 'Image') {
          const url = await loadVaultImageUrl(target)
          if (!cancelled) {
            imageUrl = url
            if (!url) error = `Could not preview ${target}.`
          }
        } else {
          const content = await ipc.readNote(target)
          const rendered = await ipc.renderMarkdown(content.text)
          if (!cancelled) html = rendered.html
        }
      } catch (e) {
        if (!cancelled) error = (e as { message?: string })?.message ?? String(e)
      } finally {
        if (!cancelled) loading = false
      }
    })()

    return () => {
      cancelled = true
    }
  })

  function followLink(link: { href: string | null; wikilink: string | null }) {
    if (link.wikilink) {
      const target = wikilinkGoal(link.wikilink, nodes, rel)
      if (target) onopenlink({ kind: 'note', rel: target })
      return
    }
    const goal = link.href ? linkGoal(link.href, rel) : ({ kind: 'none' } as const)
    if (goal.kind === 'note' || goal.kind === 'external') onopenlink(goal)
  }
</script>

<aside class="pinned" aria-label="Pinned reference" data-testid="pinned-pane">
  <header class="bar">
    <span class="crumb" title={rel}>
      <Icon name={kind === 'Image' ? 'image' : 'pin'} size={13} />
      {#if folderOf(rel)}<span class="folder">{folderOf(rel)} / </span>{/if}<b>{kind === 'Note' ? displayName(rel) : rel.slice(rel.lastIndexOf('/') + 1)}</b>
    </span>
    <span class="grow"></span>
    {#if kind === 'Note'}
      <button type="button" class="small flat" title="Open in main editor" onclick={() => onopen(rel)}>Edit</button>
    {:else if canInsert && oninsertimage}
      <button type="button" class="small flat" data-testid="pinned-insert-image" onclick={() => oninsertimage(rel)}>Insert in note</button>
    {/if}
    {#if onreveal}
      <button type="button" class="icon" title="Show in folder" aria-label="Show in folder" onclick={() => onreveal(rel)}>
        <Icon name="folder-open" size={14} />
      </button>
    {/if}
    <button type="button" class="icon" title="Close reference pane" aria-label="Close reference pane" data-testid="pinned-close" onclick={onclose}>
      <Icon name="close" size={14} />
    </button>
  </header>

  <div class="content">
    {#if loading}
      <p class="quiet pad">Loading…</p>
    {:else if error}
      <p class="warn pad">{error}</p>
    {:else if kind === 'Image'}
      <div class="img-wrap">
        {#if imageUrl}
          <img src={imageUrl} alt={rel} data-testid="pinned-image" />
        {/if}
        {#if linkedNotes.length > 0}
          <div class="linked">
            <h4>Used in notes ({linkedNotes.length})</h4>
            <ul>
              {#each linkedNotes as noteRel (noteRel)}
                <li>
                  <button type="button" class="flat" onclick={() => onopen(noteRel)}>
                    {#if folderOf(noteRel)}<span class="folder">{folderOf(noteRel)} / </span>{/if}{displayName(noteRel)}
                  </button>
                </li>
              {/each}
            </ul>
          </div>
        {/if}
      </div>
    {:else}
      <Preview {html} {rel} readonly={true} onlink={followLink} ontask={() => {}} />
    {/if}
  </div>
</aside>

<style>
  .pinned {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    border-left: 1px solid var(--line);
    background: var(--paper);
  }
  .bar {
    height: 40px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 10px 0 12px;
    border-bottom: 1px solid var(--line);
    font-size: 12.5px;
  }
  .crumb {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--muted);
  }
  .crumb b {
    color: var(--ink);
    font-weight: 500;
  }
  .folder {
    color: var(--faint);
  }
  .grow {
    flex: 1;
  }
  .small {
    font-size: 12px;
    padding: 3px 8px;
    border: 0;
    border-radius: 5px;
    background: var(--hover);
    cursor: pointer;
  }
  .icon {
    width: 26px;
    height: 26px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--muted);
  }
  .icon:hover {
    background: var(--hover);
    color: var(--ink);
  }
  .content {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
  }
  .pad {
    padding: 16px;
    font-size: 13px;
  }
  .quiet {
    color: var(--muted);
  }
  .warn {
    color: #b8863b;
  }
  .img-wrap {
    padding: 16px;
    display: grid;
    gap: 16px;
    justify-items: center;
  }
  .img-wrap img {
    max-width: 100%;
    max-height: 62vh;
    object-fit: contain;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: color-mix(in srgb, var(--ink) 4%, transparent);
  }
  .linked {
    width: 100%;
    border-top: 1px solid var(--line);
    padding-top: 12px;
    font-size: 12.5px;
  }
  .linked h4 {
    margin: 0 0 6px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--faint);
  }
  .linked ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 2px;
  }
  .linked button {
    width: 100%;
    padding: 5px 8px;
    border: 0;
    border-radius: 5px;
    background: none;
    text-align: start;
    cursor: pointer;
  }
  .linked button:hover {
    background: var(--hover);
  }
</style>
