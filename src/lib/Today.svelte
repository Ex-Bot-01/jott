<script lang="ts">
  // The start page: today's tasks, ticked where they are written, and what else is still open.
  //
  // Everything shown here is np's (`items.list`) or the file core just wrote — the page keeps no list of its own, so
  // a note edited in the editor and a box ticked here can never disagree for longer than one scan.

  import { untrack } from 'svelte'
  import * as ipc from './ipc'
  import type { Item, TodayOutcome } from './ipc'
  import {
    addDays,
    alsoOpen,
    buildTree,
    firstSeen,
    isTodayFile,
    localDay,
    openSinceLabel,
    readWindowDays,
    todayRel,
    writeWindowDays,
    type TaskNode,
  } from './today'

  let {
    vault,
    refreshSignal = 0,
    onopen,
    onchanged,
    onfinishday = null,
  }: {
    /** The open folder; the page starts over when it changes. */
    vault: string
    /** Bumped when np has indexed something, so the page asks again. */
    refreshSignal?: number
    onopen: (rel: string) => void
    /** A file was written or created, so the tree should list again. */
    onchanged: () => void
    /** Optional AI cleanup / summary of today's notes through the chat panel. */
    onfinishday?: ((today: string) => void) | null
  } = $props()

  const storage = typeof localStorage === 'undefined' ? undefined : localStorage

  let today = $state(localDay())
  let outcome = $state<TodayOutcome | null>(null)
  let items = $state<Item[]>([])
  let indexed = $state(true)
  let loading = $state(true)
  let problem = $state<string | null>(null)
  let notice = $state<string | null>(null)
  let windowDays = $state(readWindowDays(storage))
  let collapsed = $state(new Set<string>())
  let newTitle = $state('')
  let busy = $state(new Set<string>())

  const todayItems = $derived(items.filter((i) => isTodayFile(i.path, today)))
  const tree = $derived(buildTree(todayItems))
  const seen = $derived(firstSeen(items))
  const since = $derived(addDays(today, -windowDays))
  const others = $derived(alsoOpen(items, today).filter((i) => i.date >= since))
  const doneCount = $derived(todayItems.filter((i) => i.state === 'done').length)

  function key(item: Item): string {
    return `${item.path}\u0000${item.line}`
  }

  function sentence(error: unknown): string {
    if (typeof error === 'object' && error !== null && 'kind' in error && (error as { kind: unknown }).kind === 'npTooOld') {
      return 'The task list needs note-processor 0.9.0 or newer. Notes still open and save as usual.'
    }
    return typeof error === 'object' && error !== null && 'message' in error
      ? String((error as { message: unknown }).message)
      : String(error)
  }

  async function load(create: boolean) {
    problem = null
    try {
      today = localDay()
      if (create) {
        outcome = await ipc.openToday(today)
        if (outcome.created) onchanged()
      }
      const answer = await ipc.listItems({})
      items = answer.items
      indexed = answer.indexed
    } catch (error) {
      problem = sentence(error)
    } finally {
      loading = false
    }
  }

  // A new folder is a new start: open its today and read its tasks. Compared by value, because the window hands a new
  // listing object over on every re-list and only a different folder should open a day.
  let lastVault: string | null = null
  $effect(() => {
    if (vault === lastVault) return
    lastVault = vault
    loading = true
    outcome = null
    items = []
    void load(true)
  })

  // np indexed something (a save, a tick, the file core just wrote): read the tasks again, write nothing.
  let lastSignal = untrack(() => refreshSignal)
  $effect(() => {
    if (refreshSignal === lastSignal) return
    lastSignal = refreshSignal
    void load(false)
  })

  async function setDone(item: Item, box: HTMLInputElement) {
    const done = box.checked
    const k = key(item)
    if (busy.has(k)) return
    busy = new Set(busy).add(k)
    notice = null
    try {
      await ipc.setTaskDone(item.path, item.line, item.text, done)
      // np learns about it on its next scan; until then the page shows what was just written.
      items = items.map((i) => (key(i) === k ? { ...i, state: done ? 'done' : 'open' } : i))
    } catch (error) {
      notice = sentence(error)
      // The click already flipped the box, and the state behind it did not change, so nothing would redraw it: put it
      // back by hand, or the page shows a tick that is in no file.
      box.checked = item.state === 'done'
      await load(false)
    } finally {
      const next = new Set(busy)
      next.delete(k)
      busy = next
    }
  }

  function toggle(item: Item) {
    const k = key(item)
    const next = new Set(collapsed)
    if (next.has(k)) next.delete(k)
    else next.add(k)
    collapsed = next
  }

  async function newNote() {
    problem = null
    try {
      const title = newTitle.trim()
      const rel = await ipc.newDayNote(today, title === '' ? null : title)
      newTitle = ''
      onchanged()
      onopen(rel)
    } catch (error) {
      problem = sentence(error)
    }
  }

  function setWindow(value: string) {
    const n = Number(value)
    if (!Number.isInteger(n) || n < 1 || n > 365) return
    windowDays = n
    writeWindowDays(storage, n)
  }

  function longDay(day: string): string {
    return new Date(`${day}T12:00:00Z`).toLocaleDateString(undefined, {
      weekday: 'long',
      day: 'numeric',
      month: 'long',
      timeZone: 'UTC',
    })
  }
</script>

{#snippet task(node: TaskNode)}
  {@const item = node.item}
  {@const age = item.anchor ? openSinceLabel(seen.get(item.anchor), today) : null}
  <li data-testid="today-task">
    <div class="row" class:done={item.state === 'done'}>
      {#if node.children.length}
        <button
          type="button"
          class="twist"
          aria-label={collapsed.has(key(item)) ? 'Show subtasks' : 'Hide subtasks'}
          aria-expanded={!collapsed.has(key(item))}
          onclick={() => toggle(item)}>{collapsed.has(key(item)) ? '▸' : '▾'}</button
        >
      {:else}
        <span class="twist" aria-hidden="true"></span>
      {/if}
      <input
        type="checkbox"
        checked={item.state === 'done'}
        disabled={busy.has(key(item)) || item.state === 'paused'}
        aria-label={item.text}
        onchange={(event) => void setDone(item, event.currentTarget as HTMLInputElement)}
      />
      <button type="button" class="text" title="Open {item.path}" onclick={() => onopen(item.path)}>{item.text}</button>
      {#if age}<span class="age quiet">{age}</span>{/if}
    </div>
    {#if node.children.length && !collapsed.has(key(item))}
      <ul>
        {#each node.children as child (key(child.item))}
          {@render task(child)}
        {/each}
      </ul>
    {/if}
  </li>
{/snippet}

<section class="today" data-testid="today">
  <header>
    <h1>{longDay(today)}</h1>
    <span class="actions">
      <button type="button" class="primary" data-testid="today-open" onclick={() => onopen(todayRel(today))}>
        Open today’s note
      </button>
      {#if onfinishday}
        <button type="button" data-testid="today-finish" onclick={() => onfinishday(today)}>
          Finish day with AI…
        </button>
      {/if}
      <form
        class="new"
        onsubmit={(event) => {
          event.preventDefault()
          void newNote()
        }}
      >
        <input type="text" placeholder="Title (optional)" aria-label="Title of a new note for today" bind:value={newTitle} />
        <button type="submit" data-testid="today-new">New note for today</button>
      </form>
    </span>
  </header>

  {#if problem}
    <p class="warn" role="alert" data-testid="today-problem">{problem}</p>
  {/if}
  {#if notice}
    <p class="notice" role="status">{notice}</p>
  {/if}
  {#if outcome?.created && outcome.carried > 0}
    <p class="quiet" data-testid="today-carried">
      {outcome.carried} open {outcome.carried === 1 ? 'task' : 'tasks'} carried over from {longDay(outcome.carriedFrom ?? '')}.
      {#if outcome.untagged > 0}
        {outcome.untagged} of them had changed in their note since it was last indexed, so they came over as new tasks.
      {/if}
    </p>
  {/if}

  <h2>Today {#if todayItems.length}<span class="quiet">{doneCount} of {todayItems.length} done</span>{/if}</h2>
  {#if loading}
    <p class="quiet">Reading your tasks…</p>
  {:else if !indexed}
    <p class="quiet">note-processor has not read this folder yet. Tasks appear here once it has.</p>
  {:else if tree.length === 0}
    <p class="quiet" data-testid="today-empty">
      Nothing on today’s list. Write <code>- [ ] something</code> in today’s note and it shows up here.
    </p>
  {:else}
    <ul class="tasks">
      {#each tree as node (key(node.item))}
        {@render task(node)}
      {/each}
    </ul>
  {/if}

  <details class="also" data-testid="today-also">
    <summary>
      Also open <span class="quiet">({others.length}, from the last {windowDays} {windowDays === 1 ? 'day' : 'days'})</span>
    </summary>
    <label class="window quiet">
      Look back
      <input
        type="number"
        min="1"
        max="365"
        value={windowDays}
        aria-label="How many days back Also open looks"
        onchange={(event) => setWindow((event.currentTarget as HTMLInputElement).value)}
      />
      days
    </label>
    {#if others.length === 0}
      <p class="quiet">Nothing else is open in that time.</p>
    {:else}
      <ul class="tasks">
        {#each others as item (key(item))}
          {@render task({ item, children: [] })}
        {/each}
      </ul>
    {/if}
  </details>
</section>

<style>
  .today {
    overflow: auto;
    height: 100%;
    padding: 1.5rem max(1.25rem, calc((100% - 46rem) / 2));
    box-sizing: border-box;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 0.75rem;
  }
  h1 {
    margin: 0;
    font-size: 1.35rem;
  }
  h2 {
    margin: 1.4rem 0 0.4rem;
    font-size: 1rem;
    display: flex;
    gap: 0.6rem;
    align-items: baseline;
  }
  h2 .quiet {
    font-weight: normal;
    font-size: 0.85rem;
  }
  .actions,
  .new {
    display: flex;
    gap: 0.4rem;
    align-items: center;
    flex-wrap: wrap;
  }
  .new input {
    width: 11rem;
  }
  .quiet {
    color: var(--muted);
  }
  .notice {
    color: var(--muted);
    border-inline-start: 3px solid var(--line-strong);
    padding-inline-start: 0.5rem;
  }
  ul {
    list-style: none;
    margin: 0;
    padding-inline-start: 1.4rem;
  }
  ul.tasks {
    padding-inline-start: 0;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    padding: 0.15rem 0;
  }
  .row.done .text {
    color: var(--muted);
    text-decoration: line-through;
  }
  .twist {
    width: 1.1rem;
    flex: 0 0 auto;
    border: 0;
    background: none;
    padding: 0;
    color: var(--muted);
    cursor: pointer;
  }
  .text {
    border: 0;
    background: none;
    padding: 0.1rem 0.2rem;
    text-align: start;
    color: var(--ink);
    cursor: pointer;
    border-radius: 4px;
  }
  .text:hover {
    background: var(--hover);
  }
  .age {
    font-size: 0.8rem;
  }
  .also {
    margin-top: 1.6rem;
  }
  .also summary {
    cursor: pointer;
    font-weight: 600;
  }
  .window {
    display: flex;
    gap: 0.4rem;
    align-items: center;
    margin: 0.5rem 0;
    font-size: 0.85rem;
  }
  .window input {
    width: 4rem;
  }
</style>
