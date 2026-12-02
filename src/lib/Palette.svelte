<script lang="ts">
  // One box for finding and doing (Ctrl+P). Typing finds notes by name at once, from the listing the window already
  // has, and np's search inside the notes fills in below. A leading `>` lists commands instead. The search itself — the
  // debounce, the rerank step, the late-answer guard — stays in the window; this draws what it has and reports choices.

  import { untrack } from 'svelte'
  import type { NodeEntry, SearchResults } from './ipc'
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
  import { displayName, filterCommands, folderOf, matchNames, parseQuery, stepSelection, type Command, type CommandId } from './palette'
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
    oninput,
    onopen,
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
    oninput: () => void
    /** Open a note; `fromQuery` marks the words of the search that found it. */
    onopen: (rel: string, fromQuery: string) => void
    onrun: (id: CommandId) => void
    onwiden: () => void
    ontoggleorder: () => void
    onclose: () => void
  } = $props()

  let box = $state<HTMLInputElement | null>(null)
  let cursor = $state(0)
  /** The search's own numbers per row. Off by default: they explain a ranking, they do not help find a note. */
  let showScores = $state(false)

  const parsed = $derived(parseQuery(query))
  const shownCommands = $derived(parsed.mode === 'commands' ? filterCommands(commands, parsed.text) : [])
  const names = $derived(parsed.mode === 'search' ? matchNames(nodes, parsed.text) : [])
  /** np's hits, as np ordered them. A note found by name may appear here too, with the snippet that matched. */
  const hits = $derived(parsed.mode === 'search' && results ? results.hits : [])
  const rowCount = $derived(parsed.mode === 'commands' ? shownCommands.length : names.length + hits.length)

  // A new query starts at the top.
  $effect(() => {
    void query
    cursor = 0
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
    if (index < names.length) onopen(names[index].rel, '')
    else {
      const hit = hits[index - names.length]
      if (hit) onopen(hit.path, parsed.text)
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
      placeholder="Search notes, or > for commands"
      bind:value={query}
      oninput={oninput}
      onkeydown={onkey}
      aria-label="Search the vault"
      spellcheck="false"
      autocomplete="off"
    />
    <kbd>Esc</kbd>
  </label>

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
    {:else if parsed.text === ''}
      <p class="hint">Type to find a note by its name or by what it says. Start with <kbd>&gt;</kbd> for commands.</p>
    {:else}
      {#if names.length > 0}
        <div class="sec">Notes</div>
        <ul class="names" aria-label="Notes by name">
          {#each names as name, index (name.rel)}
            <li>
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
            </li>
          {/each}
        </ul>
      {/if}

      {#if results}
        <div class="sec">In your notes</div>
        <ul class="results" class:scores={showScores}>
          {#if results.hits.length === 0}
            <li class="none">
              {searchMode === 'semantic'
                ? semanticEmptySentence(results, parsed.text)
                : emptySearchSentence(results, parsed.text, awaitingIndex)}
              {#if results.offline}(np is offline — keyword search only){/if}
              {#if suggestPrefix(results, parsed.text, prefixOn || prefixOnce)}
                <button type="button" data-testid="widen-offer" onclick={onwiden}>try matching word beginnings</button>
              {/if}
            </li>
          {/if}
          {#each hits as hit, i (hit.path)}
            {@const index = names.length + i}
            {@const figures = rowFigures(hit)}
            <li>
              <button
                type="button"
                class="it"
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
                  {#each markTerms(hit.snippet ?? '', parsed.text, prefixOn) as part, k (k)}
                    {#if part.matched}<mark>{part.text}</mark>{:else}{part.text}{/if}
                  {/each}
                </span>
              </button>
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
