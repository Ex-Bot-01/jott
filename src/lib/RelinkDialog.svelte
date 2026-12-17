<script lang="ts">
  // Safe Rename / Move link-rewriting modal (Decision 9): Update all unambiguous links, or review one by one.
  // Ambiguous bare basenames never auto-update — they are always reviewed individually by a person.

  import type { LinkRewrite, RelinkPlan } from './ipc'

  let {
    plan,
    busy = false,
    onapply,
    onclose,
  }: {
    plan: RelinkPlan
    busy?: boolean
    onapply: (edits: LinkRewrite[]) => Promise<void>
    onclose: () => void
  } = $props()

  const unambiguous = $derived(plan.edits.filter((e) => !e.ambiguous))
  const ambiguous = $derived(plan.edits.filter((e) => e.ambiguous))

  let reviewing = $state(false)
  let reviewQueue = $state<LinkRewrite[]>([])
  let reviewIndex = $state(0)
  let chosen = $state<LinkRewrite[]>([])

  const currentEdit = $derived(reviewQueue[reviewIndex] ?? null)

  function startReview(items: LinkRewrite[]) {
    reviewQueue = items
    reviewIndex = 0
    chosen = []
    reviewing = true
  }

  async function updateAllUnambiguous() {
    if (unambiguous.length > 0) {
      await onapply($state.snapshot(unambiguous))
    }
    if (ambiguous.length > 0) {
      startReview(ambiguous)
    } else {
      onclose()
    }
  }

  async function stepReview(accept: boolean) {
    if (!currentEdit) return
    const nextChosen = accept ? [...chosen, currentEdit] : chosen
    if (reviewIndex + 1 < reviewQueue.length) {
      chosen = nextChosen
      reviewIndex += 1
    } else {
      if (nextChosen.length > 0) {
        await onapply($state.snapshot(nextChosen))
      }
      onclose()
    }
  }
</script>

<div class="scrim" role="presentation" onclick={() => !busy && onclose()}></div>
<div class="relink card" role="dialog" aria-modal="true" aria-label="Update links" data-testid="relink-dialog">
  {#if !reviewing}
    <h3>Update links to {plan.to}?</h3>
    <p class="lead">
      Moved <code>{plan.from}</code> → <code>{plan.to}</code>.
      {#if unambiguous.length > 0}
        <b>{unambiguous.length}</b> {unambiguous.length === 1 ? 'link' : 'links'} can be updated automatically.
      {/if}
      {#if ambiguous.length > 0}
        <b>{ambiguous.length}</b> bare {ambiguous.length === 1 ? 'link matches' : 'links match'} multiple files and must be reviewed one by one.
      {/if}
    </p>

    <ul class="preview-list">
      {#each plan.edits.slice(0, 5) as edit (edit.id)}
        <li>
          <span class="where">{edit.src}:{edit.line}{#if edit.ambiguous} <em class="ambig">ambiguous</em>{/if}</span>
          <span class="diff"><code>{edit.before}</code> → <code>{edit.after}</code></span>
        </li>
      {/each}
      {#if plan.edits.length > 5}
        <li class="more">…and {plan.edits.length - 5} more</li>
      {/if}
    </ul>

    <div class="actions">
      <button type="button" disabled={busy} onclick={onclose}>Leave as is</button>
      <button type="button" disabled={busy} data-testid="relink-review" onclick={() => startReview(plan.edits)}>
        Review one by one ({plan.edits.length})
      </button>
      {#if unambiguous.length > 0}
        <button type="button" class="primary" disabled={busy} data-testid="relink-update-all" onclick={() => void updateAllUnambiguous()}>
          Update {ambiguous.length > 0 ? `${unambiguous.length} unambiguous` : `all (${unambiguous.length})`}
        </button>
      {/if}
    </div>
  {:else if currentEdit}
    <h3>Review link {reviewIndex + 1} of {reviewQueue.length}</h3>
    <p class="where-line">
      <b>{currentEdit.src}</b> · line {currentEdit.line}
      {#if currentEdit.ambiguous}
        <span class="ambig">ambiguous basename — check before updating</span>
      {/if}
    </p>
    {#if currentEdit.snippet}
      <pre class="snippet">{currentEdit.snippet}</pre>
    {/if}
    <div class="change">
      <div><small>Before</small> <code>{currentEdit.before}</code></div>
      <div><small>After</small> <code>{currentEdit.after}</code></div>
    </div>
    <div class="actions">
      <button type="button" disabled={busy} onclick={onclose}>Cancel remaining</button>
      <button type="button" disabled={busy} data-testid="relink-skip-one" onclick={() => void stepReview(false)}>Skip</button>
      <button type="button" class="primary" disabled={busy} data-testid="relink-accept-one" onclick={() => void stepReview(true)}>
        Update this link
      </button>
    </div>
  {/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 28%);
    z-index: 44;
  }
  .relink {
    position: fixed;
    top: 16vh;
    left: 50%;
    transform: translateX(-50%);
    width: min(500px, calc(100vw - 28px));
    padding: 16px 18px;
    display: grid;
    gap: 12px;
    z-index: 45;
  }
  h3 {
    margin: 0;
    font-size: 15px;
  }
  .lead,
  .where-line {
    margin: 0;
    font-size: 13px;
    color: var(--muted);
  }
  .preview-list {
    list-style: none;
    margin: 0;
    padding: 8px 10px;
    border-radius: 6px;
    background: var(--side);
    max-height: 170px;
    overflow-y: auto;
    display: grid;
    gap: 6px;
    font-size: 12px;
  }
  .preview-list li {
    display: grid;
    gap: 2px;
  }
  .where {
    font-weight: 500;
    color: var(--ink);
  }
  .ambig {
    font-style: normal;
    font-size: 11px;
    color: #b8863b;
    margin-inline-start: 6px;
  }
  .diff {
    color: var(--muted);
    overflow-wrap: anywhere;
  }
  .more {
    color: var(--faint);
  }
  .snippet {
    margin: 0;
    padding: 8px 10px;
    border-radius: 6px;
    background: var(--side);
    font-size: 12px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .change {
    display: grid;
    gap: 4px;
    font-size: 12.5px;
  }
  .change small {
    display: inline-block;
    width: 48px;
    color: var(--faint);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
