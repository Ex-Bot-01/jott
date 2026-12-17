<script lang="ts">
  // In-note find bar (Ctrl+F while a note is open). Searches inside the open note without leaving the page.

  import { tick } from 'svelte'
  import Icon from './Icon.svelte'

  let {
    query = $bindable(''),
    currentIndex = 0,
    totalMatches = 0,
    onnext,
    onprev,
    onclose,
  }: {
    query: string
    currentIndex: number
    totalMatches: number
    onnext: () => void
    onprev: () => void
    onclose: () => void
  } = $props()

  let inputEl = $state<HTMLInputElement | null>(null)

  export async function focusAndSelect() {
    await tick()
    inputEl?.focus()
    inputEl?.select()
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'Enter') {
      event.preventDefault()
      if (event.shiftKey) onprev()
      else onnext()
    } else if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      onclose()
    } else if (event.key === 'F3') {
      event.preventDefault()
      if (event.shiftKey) onprev()
      else onnext()
    }
  }
</script>

<div class="find-bar card" role="search" aria-label="Find in note" data-testid="find-bar">
  <Icon name="search" size={14} />
  <input
    bind:this={inputEl}
    type="text"
    placeholder="Find in note…"
    aria-label="Find in note"
    data-testid="find-in-note-input"
    bind:value={query}
    {onkeydown}
    spellcheck="false"
    autocomplete="off"
  />
  <span class="count" data-testid="find-count">
    {#if query.length === 0}
      &nbsp;
    {:else if totalMatches === 0}
      No matches
    {:else}
      {currentIndex + 1} of {totalMatches}
    {/if}
  </span>
  <button type="button" class="icon" title="Previous match (Shift+Enter)" aria-label="Previous match" disabled={totalMatches === 0} onclick={onprev}>
    ↑
  </button>
  <button type="button" class="icon" title="Next match (Enter)" aria-label="Next match" disabled={totalMatches === 0} onclick={onnext}>
    ↓
  </button>
  <button type="button" class="icon" title="Close find bar (Esc)" aria-label="Close find bar" data-testid="find-close" onclick={onclose}>
    <Icon name="close" size={14} />
  </button>
</div>

<style>
  .find-bar {
    position: absolute;
    top: 8px;
    right: 18px;
    z-index: 22;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border-radius: 8px;
    background: var(--paper);
    border: 1px solid var(--line-strong);
    box-shadow: 0 4px 16px rgb(0 0 0 / 12%);
    font-size: 12.5px;
  }
  input {
    width: 175px;
    border: 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
    padding: 2px 4px;
    outline: none;
  }
  .count {
    min-width: 66px;
    text-align: end;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .icon {
    width: 24px;
    height: 24px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 0;
    border-radius: 5px;
    background: none;
    color: var(--muted);
  }
  .icon:hover:not(:disabled) {
    background: var(--hover);
    color: var(--ink);
  }
  .icon:disabled {
    opacity: 0.4;
  }
</style>
