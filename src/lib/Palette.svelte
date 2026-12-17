<script lang="ts">
  // One box for finding and doing (Ctrl+P). Typing finds notes by name at once, from the listing the window already
  // has, and np's search inside the notes fills in below. A leading `>` lists commands instead. The search itself — the
  // debounce, the rerank step, the late-answer guard — stays in the window; this draws what it has and reports choices.

  import { untrack } from 'svelte'
  import type { ImageCatalogEntry, NodeEntry, SearchResults, TagEntry } from './ipc'
  import type { SearchMode } from './searchSettings'
  import { markTerms } from './highlight'
  import { figuresNote, rerankTitle, rowFigures, rowLabel, scoreTitleFor } from './scoreLabel'
  import {
    emptySearchSentence,
    hitSuffix,
    largestMove,
    moveSentence,
    rerankMove,
    rerankSentence,
    resultsHeadline,
    searchCaveat,
    semanticEmptySentence,
    suggestPrefix,
    wideningSentence,
  } from './searchState'
  import {
    displayName,
    filterCommands,
    folderOf,
    matchImages,
    matchNames,
    matchTags,
    parseQuery,
    parseSearchPrefix,
    stepSelection,
    type Command,
    type CommandId,
    type SearchScope,
  } from './palette'
  import { loadVaultImageUrl } from './vaultImages'
  import Icon from './Icon.svelte'

  let {
    query = $bindable(),
    nodes,
    commands,
    results,
    searching,
    prefixOn,
    prefixOnce,
    searchMode,
    awaitingIndex,
    rerankOn,
    reranking,
    rerankedResults,
    retrievalResults,
    ownOrder,
    imageCatalog = [],
    tagCatalog = [],
    oninput,
    onopen,
    onopenimage,
    onpin,
    onrun,
    onwiden,
    ontoggleorder,
    onclose,
  }: {
    query: string
    nodes: NodeEntry[]
    commands: Command[]
    results: SearchResults | null
    searching: boolean
    prefixOn: boolean
    prefixOnce: boolean
    searchMode: SearchMode
    awaitingIndex: number
    rerankOn: boolean
    reranking: boolean
    rerankedResults: SearchResults | null
    retrievalResults: SearchResults | null
    ownOrder: boolean
    imageCatalog?: ImageCatalogEntry[]
    tagCatalog?: TagEntry[]
    oninput: () => void
    /** Open a note; `fromQuery` marks the words of the search that found it. */
    onopen: (rel: string, fromQuery: string) => void
    /** Open an image in the side-by-side image viewer. */
    onopenimage?: (rel: string, linkedNotes?: string[]) => void
    /** Pin a note beside the editor. */
    onpin?: (rel: string) => void
    onrun: (id: CommandId) => void
    onwiden: () => void
    ontoggleorder: () => void
    onclose: () => void
  } = $props()

  let box = $state<HTMLInputElement | null>(null)
  let cursor = $state(0)
  let showScores = $state(false)
  let chosenScope = $state<SearchScope>('all')
  let selectedTag = $state<string | null>(null)
  let thumbUrls = $state<Record<string, string>>({})

  const parsed = $derived(parseQuery(query))
  const prefixInfo = $derived(parseSearchPrefix(parsed.text))
  const activeScope = $derived<SearchScope>(prefixInfo.impliedScope ?? chosenScope)
  const effectiveText = $derived(prefixInfo.impliedScope ? prefixInfo.cleanQuery : parsed.text)

  const shownCommands = $derived(parsed.mode === 'commands' ? filterCommands(commands, parsed.text) : [])
  const names = $derived(
    parsed.mode === 'search' && (activeScope === 'all' || activeScope === 'notes')
      ? matchNames(nodes, effectiveText)
      : [],
  )
  const localImages = $derived(
    parsed.mode === 'search' && (activeScope === 'images' || (activeScope === 'all' && effectiveText.length > 0))
      ? matchImages(imageCatalog, nodes, effectiveText, activeScope === 'images' ? 20 : 4)
      : [],
  )
  const matchedTags = $derived(
    parsed.mode === 'search' && activeScope === 'tags'
      ? matchTags(tagCatalog, effectiveText)
      : [],
  )
  const tagNotes = $derived(
    activeScope === 'tags' && selectedTag
      ? (tagCatalog.find((t) => t.tag === selectedTag)?.notes ?? [])
      : [],
  )

  /** np's hits, filtered by scope: `images` shows `kind === "image"` vector hits; `notes` excludes image hits; `all` shows all. */
  const hits = $derived.by(() => {
    if (parsed.mode !== 'search' || !results) return []
    if (activeScope === 'tags') return []
    if (activeScope === 'images') return results.hits.filter((h) => h.kind === 'image')
    if (activeScope === 'notes') return results.hits.filter((h) => h.kind !== 'image')
    return results.hits
  })

  // Hydrate thumbnails for visible image matches and np image hits.
  $effect(() => {
    const rels = new Set<string>()
    for (const img of localImages) rels.add(img.rel)
    for (const hit of hits) if (hit.kind === 'image') rels.add(hit.path)
    for (const rel of rels) {
      if (thumbUrls[rel]) continue
      void loadVaultImageUrl(rel).then((url) => {
        if (url) thumbUrls = { ...thumbUrls, [rel]: url }
      })
    }
  })

  const rowCount = $derived.by(() => {
    if (parsed.mode === 'commands') return shownCommands.length
    if (activeScope === 'tags') return selectedTag ? tagNotes.length : matchedTags.length
    return names.length + localImages.length + hits.length
  })

  // A new query starts at the top.
  $effect(() => {
    void query
    void activeScope
    cursor = 0
    if (activeScope !== 'tags') selectedTag = null
  })

  // Opened on a query: select it so typing replaces it. Opened in command mode: the caret goes after the `>`.
  // Reads the query untracked: tracking it would re-select the text after every keystroke, so each letter typed
  // would replace the one before it.
  $effect(() => {
    if (!box) return
    const input = box
    untrack(() => {
      input.focus()
      if (query.startsWith('>')) input.setSelectionRange(query.length, query.length)
      else input.select()
    })
  })

  function activate(index: number) {
    if (parsed.mode === 'commands') {
      const command = shownCommands[index]
      if (command) onrun(command.id)
      return
    }
    if (activeScope === 'tags') {
      if (selectedTag) {
        const noteRel = tagNotes[index]
        if (noteRel) onopen(noteRel, `#${selectedTag}`)
      } else {
        const tag = matchedTags[index]
        if (tag) {
          if (tag.notes.length === 1) onopen(tag.notes[0], `#${tag.tag}`)
          else selectedTag = tag.tag
        }
      }
      return
    }
    if (index < names.length) {
      onopen(names[index].rel, '')
      return
    }
    const imgIdx = index - names.length
    if (imgIdx < localImages.length) {
      const img = localImages[imgIdx]
      if (onopenimage) onopenimage(img.rel, img.linkedNotes)
      else if (img.linkedNotes[0]) onopen(img.linkedNotes[0], img.name)
      return
    }
    const hit = hits[imgIdx - localImages.length]
    if (hit) {
      if (hit.kind === 'image') {
        if (onopenimage) onopenimage(hit.path, hit.linkedNotes ?? (hit.sourceNote ? [hit.sourceNote] : []))
        else if (hit.sourceNote) onopen(hit.sourceNote, effectiveText)
      } else {
        onopen(hit.path, effectiveText)
      }
    }
  }

  function onkey(event: KeyboardEvent) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      cursor = stepSelection(cursor, event.key === 'ArrowDown' ? 1 : -1, rowCount)
      document.querySelector(`[data-row="${cursor}"]`)?.scrollIntoView?.({ block: 'nearest' })
    } else if (event.key === 'Enter') {
      event.preventDefault()
      activate(cursor)
    } else if (event.key === 'Backspace' && query === '>') {
      // Out of command mode the way it was entered.
      event.preventDefault()
      query = ''
      oninput()
    }
  }

  const caveat = $derived(results ? searchCaveat(results, results.hits.length) : null)
  const widened = $derived(results ? wideningSentence(results) : null)
  const ranked = $derived(results ? rerankSentence((rerankedResults ?? results).rerank ?? null, rerankOn, reranking) : null)
  const moved = $derived(rerankedResults ? moveSentence(largestMove(rerankedResults.hits)) : null)
</script>

<div class="scrim" role="presentation" onclick={onclose}></div>
<div class="palette card" role="dialog" aria-modal="true" aria-label="Search and commands" data-testid="palette">
  <label class="q">
    <Icon name="search" size={18} />
    <input
      bind:this={box}
      type="search"
      placeholder="Search notes, images, #tags, or > for commands"
      bind:value={query}
      oninput={oninput}
      onkeydown={onkey}
      aria-label="Search the vault"
      spellcheck="false"
      autocomplete="off"
    />
    <kbd>Esc</kbd>
  </label>

  {#if parsed.mode === 'search'}
    <div class="scopes" role="tablist" aria-label="Search filter" data-testid="palette-scopes">
      {#each (['all', 'notes', 'images', 'tags'] as const) as scope (scope)}
        <button
          type="button"
          role="tab"
          class="scope"
          data-scope={scope}
          aria-selected={activeScope === scope}
          onclick={() => {
            chosenScope = scope
            selectedTag = null
            box?.focus()
          }}
        >
          {scope === 'all' ? 'All' : scope === 'notes' ? 'Notes' : scope === 'images' ? 'Images' : '#Tags'}
        </button>
      {/each}
    </div>
  {/if}

  <div class="list">
    {#if parsed.mode === 'commands'}
      <div class="sec">Commands</div>
      <ul class="commands" role="listbox" aria-label="Commands">
        {#each shownCommands as command, index (command.id)}
          <li>
            <button
              type="button"
              class="flat it"
              class:on={index === cursor}
              data-row={index}
              data-command={command.id}
              onmouseenter={() => (cursor = index)}
              onclick={() => activate(index)}
            >
              <span class="t">{command.label}</span>
              {#if command.keys}<span class="tag">{command.keys}</span>{/if}
            </button>
          </li>
        {:else}
          <li class="none">No command matches “{parsed.text}”.</li>
        {/each}
      </ul>
    {:else if activeScope === 'tags'}
      {#if selectedTag}
        <div class="sec">
          Notes tagged #{selectedTag}
          <button type="button" class="link-back" onclick={() => (selectedTag = null)}>← all tags</button>
        </div>
        <ul class="names" aria-label="Notes with tag">
          {#each tagNotes as rel, index (rel)}
            <li class="row-with-pin">
              <button
                type="button"
                class="flat it"
                class:on={index === cursor}
                data-row={index}
                data-rel={rel}
                onmouseenter={() => (cursor = index)}
                onclick={() => activate(index)}
              >
                <span class="t">{displayName(rel)}{#if folderOf(rel)}<small>{folderOf(rel)}</small>{/if}</span>
              </button>
              {#if onpin}
                <button type="button" class="pin-btn" title="Pin beside editor" aria-label="Pin {displayName(rel)}" onclick={() => { onpin(rel); onclose() }}>
                  <Icon name="pin" size={13} />
                </button>
              {/if}
            </li>
          {/each}
        </ul>
      {:else}
        <div class="sec">Tags</div>
        <ul class="names" aria-label="Tags">
          {#each matchedTags as entry, index (entry.tag)}
            <li>
              <button
                type="button"
                class="flat it"
                class:on={index === cursor}
                data-row={index}
                data-testid="palette-tag-row"
                onmouseenter={() => (cursor = index)}
                onclick={() => activate(index)}
              >
                <span class="t">#{entry.tag}</span>
                <span class="tag">{entry.count} {entry.count === 1 ? 'note' : 'notes'}</span>
              </button>
            </li>
          {:else}
            <li class="none">No tags found{effectiveText ? ` matching “#${effectiveText}”` : ' in this folder yet'}.</li>
          {/each}
        </ul>
      {/if}
    {:else if parsed.text === '' && activeScope !== 'images'}
      <p class="hint">Type to find a note or image, <kbd>#</kbd> for tags, or <kbd>&gt;</kbd> for commands.</p>
    {:else}
      {#if names.length > 0}
        <div class="sec">Notes</div>
        <ul class="names" aria-label="Notes by name">
          {#each names as name, index (name.rel)}
            <li class="row-with-pin">
              <button
                type="button"
                class="flat it"
                class:on={index === cursor}
                data-row={index}
                data-rel={name.rel}
                onmouseenter={() => (cursor = index)}
                onclick={() => activate(index)}
              >
                <span class="t">{name.name}{#if name.folder}<small>{name.folder}</small>{/if}</span>
              </button>
              {#if onpin}
                <button type="button" class="pin-btn" title="Pin beside editor" aria-label="Pin {name.name}" onclick={() => { onpin(name.rel); onclose() }}>
                  <Icon name="pin" size={13} />
                </button>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}

      {#if localImages.length > 0 || activeScope === 'images'}
        <div class="sec">Images</div>
        <ul class="images-list" aria-label="Images">
          {#each localImages as img, idx (img.rel)}
            {@const index = names.length + idx}
            <li>
              <button
                type="button"
                class="flat it img-row"
                class:on={index === cursor}
                data-row={index}
                data-image-rel={img.rel}
                onmouseenter={() => (cursor = index)}
                onclick={() => activate(index)}
              >
                {#if thumbUrls[img.rel]}
                  <img class="thumb" src={thumbUrls[img.rel]} alt={img.name} />
                {:else}
                  <span class="thumb placeholder"><Icon name="image" size={16} /></span>
                {/if}
                <span class="img-meta">
                  <span class="t">{img.name}{#if img.folder}<small>{img.folder}</small>{/if}</span>
                  {#if img.altTexts.length > 0}
                    <span class="img-caption">“{img.altTexts[0]}”</span>
                  {/if}
                  {#if img.linkedNotes.length > 0}
                    <span class="img-links">Used in {img.linkedNotes.map(displayName).join(', ')}</span>
                  {/if}
                </span>
              </button>
            </li>
          {:else}
            {#if activeScope === 'images' && hits.length === 0 && !searching}
              <li class="none">No images found{effectiveText ? ` matching “${effectiveText}”` : ' in this folder yet'}.</li>
            {/if}
          {/each}
        </ul>
      {/if}

      {#if results && (activeScope !== 'images' || hits.length > 0)}
        <div class="sec">{activeScope === 'images' ? 'Images by meaning' : 'In your notes'}</div>
        <ul class="results" class:scores={showScores}>
          {#if hits.length === 0}
            <li class="none">
              {searchMode === 'semantic'
                ? semanticEmptySentence(results, effectiveText)
                : emptySearchSentence(results, effectiveText, awaitingIndex)}
              {#if results.offline}(np is offline — keyword search only){/if}
              {#if suggestPrefix(results, effectiveText, prefixOn || prefixOnce)}
                <button type="button" data-testid="widen-offer" onclick={onwiden}>try matching word beginnings</button>
              {/if}
            </li>
          {/if}
          {#each hits as hit, i (`${hit.kind}:${hit.path}`)}
            {@const index = names.length + localImages.length + i}
            {@const figures = rowFigures(hit)}
            <li class="row-with-pin">
              <button
                type="button"
                class="it"
                class:img-row={hit.kind === 'image'}
                class:on={index === cursor}
                data-row={index}
                aria-label={rowLabel({
                  path: hit.path,
                  snippet: hit.snippet,
                  score: hit.score,
                  cosine: hit.cosine,
                  matchedExactly: hit.matchedExactly,
                  rerankScore: hit.rerankScore,
                })}
                onmouseenter={() => (cursor = index)}
                onclick={() => activate(index)}
              >
                {#if hit.kind === 'image'}
                  {#if thumbUrls[hit.path]}
                    <img class="thumb" src={thumbUrls[hit.path]} alt={hit.path} />
                  {:else}
                    <span class="thumb placeholder"><Icon name="image" size={16} /></span>
                  {/if}
                  <span class="img-meta">
                    <span class="t"><span class="hit-path" data-path={hit.path}>{hit.path.slice(hit.path.lastIndexOf('/') + 1)}</span>{#if folderOf(hit.path)}<small>{folderOf(hit.path)}</small>{/if}</span>
                    <span class="img-links">
                      image · by meaning{#if hit.linkedNotes?.length} · used in {hit.linkedNotes.map(displayName).join(', ')}{:else if hit.sourceNote} · in {displayName(hit.sourceNote)}{/if}
                    </span>
                  </span>
                {:else}
                  <span class="t"><span class="hit-path" data-path={hit.path}>{displayName(hit.path)}</span>{#if folderOf(hit.path)}<small>{folderOf(hit.path)}</small>{/if}</span>
                  <span class="tags">
                    {#if hitSuffix(hit) !== null}<span class="hit-kind">{hitSuffix(hit)}</span>{/if}
                    {#if rerankMove(hit) !== null}
                      <span class="hit-kind move" data-testid="hit-rerank" title="Where the search itself had put this note, before the ranking model reordered the top results">{rerankMove(hit)}</span>
                    {/if}
                    <span class="hit-numbers">
                      {#if figures.rank !== null}
                        <span class="hit-score" data-testid="hit-score" title={rerankTitle(hit) ?? `${scoreTitleFor(hit)}${figuresNote(hit)}`}>{figures.rank}</span>
                      {/if}
                      {#if figures.meaning !== null}
                        <span class="hit-meaning" data-testid="hit-meaning" title={`${scoreTitleFor(hit)}${figuresNote(hit)}`}>{figures.meaning}</span>
                      {/if}
                    </span>
                  </span>
                  <span class="hit-snippet">
                    {#each markTerms(hit.snippet ?? '', effectiveText, prefixOn || prefixOnce) as part, k (k)}
                      {#if part.matched}<mark>{part.text}</mark>{:else}{part.text}{/if}
                    {/each}
                  </span>
                {/if}
              </button>
              {#if onpin && hit.kind !== 'image'}
                <button type="button" class="pin-btn" title="Pin beside editor" aria-label="Pin {displayName(hit.path)}" onclick={() => { onpin(hit.path); onclose() }}>
                  <Icon name="pin" size={13} />
                </button>
              {/if}
            </li>
          {/each}
          {#if resultsHeadline(results.hits.length)}
            <li class="mode">
              <details>
                <summary>{resultsHeadline(results.hits.length)}{searching ? ' · searching…' : ''}{reranking ? ' · reordering…' : ''}</summary>
                <div class="detail">
                  {#if widened}<span class="caveat">{widened}</span>{/if}
                  {#if caveat}<span class="caveat">{caveat}</span>{/if}
                  {#if ranked}<span class="caveat" data-testid="rerank-line" title={ranked.title ?? undefined}>{ranked.text}{#if moved && !ownOrder}{` · ${moved}`}{/if}</span>{/if}
                  <span class="detail-buttons">
                    <button type="button" class="link" data-testid="scores-toggle" onclick={() => (showScores = !showScores)}>
                      {showScores ? 'hide the scores' : 'show the scores'}
                    </button>
                    {#if moved && retrievalResults}
                      <button type="button" class="link order-toggle" data-testid="rerank-toggle" onclick={ontoggleorder}>
                        {ownOrder ? 'show the reordered list' : 'show the search’s own order'}
                      </button>
                    {/if}
                  </span>
                </div>
              </details>
            </li>
          {:else}
            {#if caveat}<li class="mode quiet">{caveat}</li>{/if}
            {#if searching}<li class="mode quiet">searching…</li>{/if}
          {/if}
        </ul>
      {:else if searching}
        <p class="hint">Searching…</p>
      {/if}
    {/if}
  </div>

  <footer>
    <span><kbd>↑</kbd><kbd>↓</kbd> choose</span>
    <span><kbd>↵</kbd> {parsed.mode === 'commands' ? 'run' : 'open'}</span>
    <span class="grow"></span>
    <span>{parsed.mode === 'commands' ? 'Backspace for search' : '> for commands'}</span>
  </footer>
</div>

<style>
  .palette {
    position: fixed;
    top: 11vh;
    left: 50%;
    transform: translateX(-50%);
    width: min(640px, 94vw);
    max-height: 72vh;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    z-index: 41;
  }
  .q {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 50px;
    padding: 0 16px;
    border-bottom: 1px solid var(--line);
    color: var(--faint);
    flex: none;
  }
  .q input {
    flex: 1;
    border: 0;
    background: none;
    padding: 0;
    font-size: 16px;
    color: var(--ink);
    box-shadow: none;
    outline: none;
  }
  .q input::-webkit-search-cancel-button {
    display: none;
  }
  .scopes {
    display: flex;
    gap: 4px;
    padding: 6px 14px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .scope {
    padding: 3px 10px;
    font-size: 12px;
    border: 0;
    border-radius: 999px;
    background: none;
    color: var(--muted);
    cursor: pointer;
  }
  .scope:hover {
    background: var(--hover);
    color: var(--ink);
  }
  .scope[aria-selected='true'] {
    background: var(--selected);
    color: var(--ink);
    font-weight: 600;
  }
  .row-with-pin {
    position: relative;
    display: flex;
    align-items: center;
  }
  .row-with-pin > .it {
    flex: 1;
    min-width: 0;
  }
  .pin-btn {
    opacity: 0;
    width: 26px;
    height: 26px;
    margin-inline-end: 10px;
    padding: 0;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--muted);
    cursor: pointer;
  }
  .row-with-pin:hover .pin-btn,
  .pin-btn:focus-visible {
    opacity: 1;
  }
  .pin-btn:hover {
    background: var(--hover);
    color: var(--ink);
  }
  .img-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .thumb {
    width: 40px;
    height: 40px;
    border-radius: 6px;
    object-fit: cover;
    border: 1px solid var(--line);
    flex: none;
    background: var(--side);
  }
  .thumb.placeholder {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--faint);
  }
  .img-meta {
    display: grid;
    gap: 1px;
    min-width: 0;
    flex: 1;
  }
  .img-caption {
    font-size: 12px;
    color: var(--muted);
    font-style: italic;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .img-links {
    font-size: 11.5px;
    color: var(--faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .link-back {
    margin-inline-start: 8px;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: 11px;
    text-transform: none;
    letter-spacing: 0;
    cursor: pointer;
  }
  .list {
    overflow-y: auto;
    padding-bottom: 6px;
    min-height: 0;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .sec {
    padding: 10px 16px 4px;
    font-size: 11px;
    color: var(--faint);
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }
  .hint {
    margin: 0;
    padding: 18px 16px;
    color: var(--muted);
  }
  .it {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 2px 12px;
    width: calc(100% - 12px);
    margin: 0 6px;
    padding: 8px 10px;
    text-align: start;
    border: 0;
    border-radius: 7px;
    background: none;
    color: inherit;
  }
  .it.on,
  .it:hover {
    background: var(--selected);
  }
  .t {
    font-weight: 500;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .t small {
    color: var(--faint);
    font-weight: 400;
    margin-inline-start: 8px;
    font-size: 12px;
  }
  .tag,
  .tags {
    font-size: 11.5px;
    color: var(--faint);
    display: flex;
    gap: 8px;
    align-items: baseline;
  }
  .hit-snippet {
    grid-column: 1 / -1;
    color: var(--muted);
    font-size: 12.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  mark {
    background: color-mix(in srgb, #c98a1b 30%, transparent);
    color: inherit;
    border-radius: 2px;
  }
  .hit-numbers {
    display: none;
    gap: 6px;
    font-variant-numeric: tabular-nums;
  }
  .scores .hit-numbers {
    display: inline-flex;
  }
  .none {
    padding: 8px 16px;
    color: var(--muted);
    font-size: 13px;
  }
  .none button {
    margin-inline-start: 6px;
  }
  .mode {
    padding: 6px 16px 0;
    font-size: 12px;
    color: var(--faint);
  }
  .mode summary {
    cursor: default;
    list-style-position: inside;
  }
  .detail {
    display: grid;
    gap: 3px;
    padding: 4px 0 2px 14px;
  }
  .detail-buttons {
    display: flex;
    gap: 12px;
  }
  button.link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-size: 12px;
  }
  footer {
    display: flex;
    gap: 16px;
    padding: 8px 16px;
    border-top: 1px solid var(--line);
    color: var(--faint);
    font-size: 12px;
    flex: none;
  }
  footer span {
    display: inline-flex;
    gap: 4px;
    align-items: center;
  }
  footer .grow {
    flex: 1;
  }
</style>
