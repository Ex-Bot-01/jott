<script lang="ts">
  // One card in the bottom-right corner. Whether it goes by itself is `toasts.ts`'s rule; what it says is the caller's.

  import type { Snippet } from 'svelte'
  import { lifetime, type ToastKind } from './toasts'
  import Icon from './Icon.svelte'

  let {
    kind,
    testid,
    tone = 'neutral',
    ondismiss,
    children,
  }: {
    kind: ToastKind
    testid?: string
    tone?: 'neutral' | 'warn'
    /** Present when the card can be closed; a download in progress has nothing to close. */
    ondismiss?: () => void
    children: Snippet
  } = $props()

  $effect(() => {
    const ms = lifetime(kind)
    if (ms === null || !ondismiss) return
    const timer = setTimeout(() => ondismiss?.(), ms)
    return () => clearTimeout(timer)
  })
</script>

<div class="toast card" data-testid={testid} data-kind={kind} data-tone={tone} role={kind === 'problem' ? 'alert' : 'status'}>
  <div class="body">{@render children()}</div>
  {#if ondismiss}
    <button type="button" class="icon close" title="Dismiss" aria-label="Dismiss" onclick={ondismiss}><Icon name="close" size={14} /></button>
  {/if}
</div>

<style>
  .toast {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    width: 340px;
    max-width: calc(100vw - 32px);
    padding: 12px 10px 12px 14px;
    font-size: 12.5px;
    pointer-events: auto;
  }
  .toast[data-tone='warn'] {
    box-shadow: var(--shadow), inset 3px 0 0 #c98a1b;
  }
  .body {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 6px;
  }
  .body :global(p) {
    margin: 0;
  }
  .body :global(.buttons) {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .body :global(progress) {
    width: 100%;
    height: 4px;
    accent-color: var(--accent);
  }
  .close {
    width: 22px;
    height: 22px;
    flex: none;
  }
</style>
