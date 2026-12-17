<script lang="ts">
  // The rendered note: the reading view, and the right half of the split view.
  //
  // The markup comes from core (`render.rs`), already sanitised by an allow-list — this is the one `{@html}` in the
  // window, and `csp.test.ts` holds it to this file. Nothing here fetches anything: images are links, and a click on a
  // link is handed to the window, which decides whether it opens a note, opens outside, or does nothing.

  import { tick } from 'svelte'
  import { linkGoal } from './noteLinks'
  import { isRasterImageName, loadVaultImageUrl } from './vaultImages'

  let {
    html,
    rel = null,
    onlink,
    ontask,
    onjump,
    scroller = $bindable(),
    readonly = false,
  }: {
    html: string
    /** Vault-relative path of the rendered note, so relative local images resolve safely inside the vault. */
    rel?: string | null
    /** A link was clicked: its address as written, or the target of a `[[wikilink]]`. */
    onlink: (link: { href: string | null; wikilink: string | null }) => void
    /** A task box was clicked: the source line its task is on. */
    ontask: (line: number) => void
    /** A block was double-clicked: put the caret on its source line. */
    onjump?: (line: number) => void
    /** The scrolling element, for keeping the two halves of the split view together. */
    scroller?: HTMLElement
    readonly?: boolean
  } = $props()

  let articleEl = $state<HTMLElement | null>(null)

  $effect(() => {
    void html
    const noteRel = rel ?? ''
    let cancelled = false
    void tick().then(() => {
      if (cancelled || !articleEl) return
      const anchors = articleEl.querySelectorAll<HTMLAnchorElement>('a.image')
      for (const anchor of anchors) {
        const href = anchor.getAttribute('href') ?? ''
        const goal = linkGoal(href, noteRel)
        if (goal.kind !== 'note' || !isRasterImageName(goal.rel)) continue
        const altText = (anchor.textContent ?? '').trim()
        void loadVaultImageUrl(goal.rel).then((blobUrl) => {
          if (cancelled || !blobUrl || !anchor.isConnected) return
          if (anchor.dataset.hydratedUrl === blobUrl) return
          anchor.dataset.hydratedUrl = blobUrl
          anchor.classList.add('hydrated-image')
          anchor.textContent = ''
          const img = document.createElement('img')
          img.src = blobUrl
          img.alt = altText || goal.rel
          img.className = 'vault-preview-img'
          anchor.appendChild(img)
          if (altText) {
            const cap = document.createElement('span')
            cap.className = 'vault-preview-caption'
            cap.textContent = altText
            anchor.appendChild(cap)
          }
        })
      }
    })
    return () => {
      cancelled = true
    }
  })

  function onclick(event: MouseEvent) {
    const target = event.target instanceof Element ? event.target : null
    if (!target) return
    const box = target.closest<HTMLElement>('.task-box')
    if (box) {
      event.preventDefault()
      const line = Number(box.dataset.line)
      if (!readonly && Number.isInteger(line)) ontask(line)
      return
    }
    const link = target.closest<HTMLAnchorElement>('a')
    if (!link) return
    // Never let the webview navigate: the window would replace itself with whatever the note pointed at.
    event.preventDefault()
    const wikilink = link.dataset.wikilink ?? null
    const href = link.getAttribute('href')
    if (!wikilink && href?.startsWith('#')) {
      const id = decodeURIComponent(href.slice(1))
      scroller?.querySelector(`[id="fn-${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'center' })
      return
    }
    onlink({ href: wikilink ? null : href, wikilink })
  }

  function ondblclick(event: MouseEvent) {
    const block = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-line]') : null
    const line = Number(block?.dataset.line)
    if (onjump && Number.isInteger(line)) onjump(line)
  }
</script>

<div class="preview" bind:this={scroller} data-testid="preview">
  <!-- Task boxes and links are reached by mouse here; the editor half (or Ctrl+Enter there) is the keyboard route. -->
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
  <article class="doc" bind:this={articleEl} {onclick} {ondblclick}>
    {@html html}
  </article>
</div>

<style>
  .preview {
    position: relative;
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    background: var(--paper);
  }
  .doc {
    max-width: 700px;
    margin: 0 auto;
    padding: 1.5rem max(1.5rem, 4%) 40vh;
    font-family: ui-sans-serif, system-ui, 'Segoe UI', Roboto, sans-serif;
    font-size: 15.5px;
    line-height: 1.7;
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .doc :global(h1),
  .doc :global(h2),
  .doc :global(h3),
  .doc :global(h4),
  .doc :global(h5),
  .doc :global(h6) {
    margin: 1.2em 0 0.4em;
    line-height: 1.3;
  }
  .doc :global(h1) {
    font-size: 1.75em;
    letter-spacing: -0.01em;
  }
  .doc :global(h2) {
    font-size: 1.3em;
  }
  .doc :global(h3) {
    font-size: 1.15em;
  }
  .doc :global(.blk:first-child > :first-child) {
    margin-top: 0;
  }
  .doc :global(p),
  .doc :global(ul),
  .doc :global(ol),
  .doc :global(blockquote),
  .doc :global(pre),
  .doc :global(table) {
    margin: 0 0 0.9em;
  }
  .doc :global(a) {
    color: var(--accent);
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .doc :global(a.image:not(.hydrated-image))::before {
    content: '🖼 ';
  }
  .doc :global(a.image.hydrated-image) {
    display: inline-grid;
    gap: 4px;
    max-width: 100%;
    text-decoration: none;
    margin: 0.35em 0;
  }
  .doc :global(.vault-preview-img) {
    max-width: 100%;
    max-height: 460px;
    height: auto;
    border-radius: 6px;
    border: 1px solid var(--line);
    display: block;
  }
  .doc :global(.vault-preview-caption) {
    font-size: 0.84em;
    color: var(--muted);
  }
  .doc :global(.task-anchor) {
    display: none;
  }
  .doc :global(code) {
    font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
    font-size: 0.9em;
    padding: 0.1em 0.3em;
    border-radius: 3px;
    background: color-mix(in srgb, currentColor 10%, transparent);
  }
  .doc :global(pre) {
    padding: 0.8em 1em;
    border-radius: 6px;
    background: color-mix(in srgb, currentColor 7%, transparent);
    overflow-x: auto;
  }
  .doc :global(pre code) {
    padding: 0;
    background: none;
  }
  .doc :global(blockquote) {
    padding: 0 0 0 1em;
    border-left: 3px solid var(--line-strong);
    color: var(--muted);
  }
  .doc :global(table) {
    border-collapse: collapse;
    display: block;
    overflow-x: auto;
  }
  .doc :global(th),
  .doc :global(td) {
    padding: 0.35em 0.75em;
    border: 1px solid var(--line-strong);
    text-align: left;
  }
  .doc :global(th) {
    background: var(--hover);
  }
  .doc :global(hr) {
    border: 0;
    border-top: 1px solid var(--line-strong);
    margin: 1.5em 0;
  }
  .doc :global(li:has(> .task-box)) {
    list-style: none;
    margin-left: -1.3em;
  }
  .doc :global(.task-box) {
    display: inline-block;
    width: 0.95em;
    height: 0.95em;
    margin-right: 0.45em;
    vertical-align: -0.12em;
    border: 1.5px solid var(--muted);
    border-radius: 3px;
    cursor: pointer;
  }
  .doc :global(.task-box[aria-checked='true']) {
    background: var(--accent);
    border-color: var(--accent);
    box-shadow: inset 0 0 0 2px var(--paper);
  }
  .doc :global(li:has(> .task-box[aria-checked='true'])) {
    color: var(--muted);
    text-decoration: line-through;
  }
  .doc :global(.footnote-definition) {
    display: flex;
    gap: 0.4em;
    font-size: 0.9em;
    color: var(--muted);
  }
  .doc :global(.footnote-definition p) {
    margin: 0;
  }
</style>
